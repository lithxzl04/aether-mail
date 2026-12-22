//! D19–20. One synthetic account, one outstanding change and one queued edit per ID.
use super::*;
use std::collections::BTreeMap;

#[path = "set/checks.rs"]
mod checks;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Ready,
    Unknown,
    Refresh,
    Blocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Intent {
    revision: u64,
    seen: bool,
    status: Status,
}

type Pending = BTreeMap<&'static str, Intent>;

fn flags() -> Pending {
    [("A", true), ("B", false)]
        .into_iter()
        .map(|(id, seen)| {
            (
                id,
                Intent {
                    revision: 1,
                    seen,
                    status: Status::Ready,
                },
            )
        })
        .collect()
}

// Membership in updated is success, even when the value is null. Check both maps
// before consuming either because SetResponse::updated prefers success on overlap.
fn settle(pending: &mut Pending, sent: &Pending, base: &str, reply: TaggedMethodResponse) {
    let mut result = match reply.unwrap_method_response() {
        MethodResponse::Error(e) if e.error() == &MethodErrorType::StateMismatch => {
            for (id, change) in pending {
                if sent.get(id) == Some(change) {
                    change.status = Status::Refresh;
                }
            }
            return;
        }
        MethodResponse::SetEmail(result)
            if result.account_id() == Some("a")
                && result.old_state().is_none_or(|old| old == base)
                && !result.new_state().is_empty() =>
        {
            result
        }
        _ => return,
    };
    let mut reported = BTreeSet::new();
    for id in result
        .updated_ids()
        .into_iter()
        .flatten()
        .chain(result.not_updated_ids().into_iter().flatten())
    {
        if !sent.contains_key(id.as_str()) || !reported.insert(id.as_str()) {
            return;
        }
    }
    pending.retain(|id, change| {
        if sent.get(id) != Some(change) {
            return true;
        }
        match result.updated(id) {
            Ok(_) => return false,
            Err(jmap_client::Error::Set(_)) => change.status = Status::Blocked,
            _ => {} // Missing result. Keep the uncertain operation.
        }
        true
    });
}

async fn write(
    clock: &LoginClock,
    session: &Session,
    pending: &mut Pending,
    base: &str,
) -> Result<bool, Failure> {
    write_with(clock, session, pending, base, |_| {}).await
}

// `claimed` runs after the claim and before any I/O. D23 saves the record there.
async fn write_with(
    clock: &LoginClock,
    session: &Session,
    pending: &mut Pending,
    base: &str,
    claimed: impl FnOnce(&Pending),
) -> Result<bool, Failure> {
    let account = session.account("a").ok_or(Failure::Unavailable)?;
    let max = session
        .core_capabilities()
        .ok_or(Failure::Unavailable)?
        .max_objects_in_set()
        .min(125);
    if !session.has_capability(MAIL)
        || account.capability(MAIL).is_none()
        || account.is_read_only()
        || pending.is_empty()
        || pending.len() > max
        || pending
            .values()
            .any(|change| change.status != Status::Ready)
    {
        return Err(Failure::Unavailable);
    }
    let mut update = json!({});
    for (id, change) in pending.iter() {
        let seen = if change.seen {
            json!(true)
        } else {
            Value::Null
        };
        update[*id] = json!({"keywords/$seen":seen});
    }
    let bytes = json!({"using":[CORE, MAIL],"methodCalls":[["Email/set",{
        "accountId":"a","ifInState":base,"update":update},"s0"]]})
    .to_string()
    .into_bytes();

    // Model the writer's claim before any network I/O. Cancellation leaves Unknown.
    for change in pending.values_mut() {
        change.status = Status::Unknown;
    }
    claimed(pending);
    let sent = pending.clone();
    match exchange(clock, &transport(), session, bytes).await {
        Ok((reply, changed)) => {
            settle(pending, &sent, base, reply);
            Ok(changed)
        }
        Err(error @ (Failure::Unavailable | Failure::Waiting)) => {
            // The request exceeded a preflight limit or the login is paused. It never left
            // this process.
            for change in pending.values_mut() {
                change.status = Status::Ready;
            }
            Err(error)
        }
        Err(error) => Err(error),
    }
}

#[tokio::test]
async fn pinned_keyword_removal_serializes_false() {
    let (client, _) = session().await;
    let mut request = client.build().account_id("a");
    request.set_email().update("B").keyword("$seen", false);
    let wire = serde_json::to_value(&request).unwrap();
    assert_eq!(
        wire["methodCalls"][0][1]["update"]["B"]["keywords/$seen"],
        false
    );
}

#[tokio::test]
async fn partial_receipt_survives_session_change() {
    let clock = LoginClock::default();
    let (client, listener) = session().await;
    let session = client.session();
    let mut pending = flags();
    let body = json!({"sessionState":"changed","methodResponses":[["Email/set",{
        "accountId":"a","oldState":"before","newState":"after","updated":{"A":null},
        "notUpdated":{"B":{"type":"forbidden"}}},"s0"]]})
    .to_string();
    let (wire, changed) = tokio::join!(
        serve(&listener, "POST /api", &body, false),
        write(&clock, &session, &mut pending, "before")
    );
    assert_eq!(
        wire["methodCalls"],
        json!([["Email/set",{
        "accountId":"a","ifInState":"before","update":{
            "A":{"keywords/$seen":true},"B":{"keywords/$seen":null}
        }},"s0"]])
    );
    assert!(changed.unwrap());
    assert!(!pending.contains_key("A"));
    assert_eq!(
        pending["B"],
        Intent {
            status: Status::Blocked,
            ..flags()["B"]
        }
    );
    assert_eq!(
        write(&clock, &session, &mut pending, "after").await,
        Err(Failure::Unavailable)
    );
}

async fn read_flags(
    clock: &LoginClock,
    client: &Client,
    session: &Session,
    requested: &Pending,
) -> Result<TaggedMethodResponse, Failure> {
    let max = session
        .core_capabilities()
        .ok_or(Failure::Unavailable)?
        .max_objects_in_get()
        .min(125);
    if !session.has_capability(MAIL)
        || session
            .account("a")
            .and_then(|a| a.capability(MAIL))
            .is_none()
        || requested.is_empty()
        || requested.len() > max
    {
        return Err(Failure::Unavailable);
    }
    let mut read = client.build().account_id("a");
    read.get_email()
        .ids(requested.keys().copied())
        .properties([Property::Id, Property::Keywords]);
    let reply = single(clock, &transport(), session, read).await?;
    if reply.is_error() {
        return match reply.unwrap_method_response() {
            MethodResponse::Error(e) if e.error() == &MethodErrorType::ServerUnavailable => {
                Err(Failure::Backoff(Duration::ZERO))
            }
            _ => Err(Failure::UnexpectedResponse),
        };
    }
    Ok(reply)
}

// A read confirms the requested revision's goal, never the cause of the flag change.
fn reconcile(
    pending: &mut Pending,
    requested: &Pending,
    reply: TaggedMethodResponse,
) -> Option<String> {
    let get = reply.unwrap_get_email().ok()?;
    if get.account_id() != Some("a")
        || !get.not_found().is_empty()
        || get.list().len() != requested.len()
        || get.state().is_empty()
    {
        return None;
    }
    let mut staged = pending.clone();
    let mut observed = BTreeSet::new();
    for mail in get.list() {
        let id = mail.id()?;
        let intent = requested.get(id)?;
        if !observed.insert(id) || !matches!(intent.status, Status::Refresh | Status::Unknown) {
            return None;
        }
        // keywords() returns an empty list even when the property is absent.
        let record = serde_json::to_value(mail).ok()?;
        let keys = record.get("keywords")?.as_object()?;
        if keys.values().any(|value| value != true) {
            return None;
        }
        if staged.get(id) != Some(intent) {
            continue;
        }
        if intent.seen == keys.contains_key("$seen") {
            staged.remove(id);
        } else if intent.status == Status::Refresh {
            staged.get_mut(id)?.status = Status::Blocked;
        }
    }
    *pending = staged;
    Some(get.state().to_owned())
}

#[tokio::test]
async fn stale_base_requires_a_read_before_reconsidering_flags() {
    let clock = LoginClock::default();
    let (client, listener) = session().await;
    let session = client.session();
    let mut pending = flags();
    let body = json!({"sessionState":"session","methodResponses":[["error",{"type":"stateMismatch"},"s0"]]}).to_string();
    let (_, changed) = tokio::join!(
        serve(&listener, "POST /api", &body, false),
        write(&clock, &session, &mut pending, "before")
    );
    assert!(!changed.unwrap());
    assert_eq!(pending.len(), 2);
    assert!(
        pending
            .values()
            .all(|change| change.status == Status::Refresh)
    );
    assert_eq!(
        write(&clock, &session, &mut pending, "before").await,
        Err(Failure::Unavailable)
    );

    let requested = pending.clone();
    let body = json!({"sessionState":"session","methodResponses":[["Email/get",{
        "accountId":"a","state":"fresh","list":[
            {"id":"B","keywords":{"$seen":true,"$flagged":true}},
            {"id":"A","keywords":{"$seen":true}}
        ],"notFound":[]},"s0"]]})
    .to_string();
    let (wire, reply) = tokio::join!(
        serve(&listener, "POST /api", &body, false),
        read_flags(&clock, &client, &session, &requested)
    );
    assert_eq!(wire["methodCalls"][0][0], "Email/get");
    assert_eq!(
        reconcile(&mut pending, &requested, reply.unwrap()).as_deref(),
        Some("fresh")
    );
    assert_eq!(
        pending,
        Pending::from([(
            "B",
            Intent {
                status: Status::Blocked,
                ..flags()["B"]
            }
        )])
    );
}

async fn observe_flags(
    client: &Client,
    listener: &TcpListener,
    pending: &mut Pending,
    queued: &mut Pending,
    state: &str,
    list: Value,
) {
    let clock = LoginClock::default();
    let session = client.session();
    let requested = pending.clone();
    let body = json!({"sessionState":"session","methodResponses":[["Email/get",{
        "accountId":"a","state":state,"notFound":[],"list":list
    },"s0"]]})
    .to_string();
    let (wire, reply) = tokio::join!(
        serve(listener, "POST /api", &body, false),
        read_flags(&clock, client, &session, &requested)
    );
    let ids: Vec<_> = requested.keys().collect();
    assert_eq!(
        wire["methodCalls"],
        json!([["Email/get",{
        "accountId":"a","ids":ids,"properties":["id","keywords"]},"s0"]])
    );
    assert_eq!(
        reconcile(pending, &requested, reply.unwrap()).as_deref(),
        Some(state)
    );

    // A successor stays behind an uncertain head. Promotion schedules a fresh read only.
    queued.retain(|id, edit| {
        if pending.contains_key(id) {
            return true;
        }
        pending.insert(
            id,
            Intent {
                status: Status::Refresh,
                ..*edit
            },
        );
        false
    });
}

#[tokio::test]
async fn lost_reply_readback_preserves_successors_without_replaying() {
    let clock = LoginClock::default();
    let (client, listener) = session().await;
    let session = client.session();
    let mut pending = flags();
    let (_, result) = tokio::join!(
        serve_wire(&listener, "POST /api", "Content-Length: 64\r\n\r\n{", false),
        write(&clock, &session, &mut pending, "before")
    );
    assert_eq!(result, Err(Failure::Interrupted));
    assert!(
        pending
            .values()
            .all(|change| change.status == Status::Unknown)
    );
    assert_eq!(
        write(&clock, &session, &mut pending, "before").await,
        Err(Failure::Unavailable)
    );

    // Both edits arrive after dispatch. B's new value already matches the server,
    // but the earlier unset could still complete after this read.
    let mut queued = flags();
    for change in queued.values_mut() {
        change.revision += 1;
        change.seen = !change.seen;
        change.status = Status::Blocked;
    }
    let later = queued.clone();
    let uncertain_b = pending["B"];
    observe_flags(
        &client,
        &listener,
        &mut pending,
        &mut queued,
        "first",
        json!([
            {"id":"A","keywords":{"$seen":true}},{"id":"B","keywords":{"$seen":true}}
        ]),
    )
    .await;
    assert_eq!(
        pending["A"],
        Intent {
            status: Status::Refresh,
            ..later["A"]
        }
    );
    assert_eq!(pending["B"], uncertain_b);
    assert_eq!(queued, Pending::from([("B", later["B"])]));
    assert_eq!(
        write(&clock, &session, &mut pending, "first").await,
        Err(Failure::Unavailable)
    );

    // The second observation satisfies A's new edit and B's old one.
    observe_flags(
        &client,
        &listener,
        &mut pending,
        &mut queued,
        "later",
        json!([
            {"id":"B","keywords":{}},{"id":"A","keywords":{}}
        ]),
    )
    .await;
    assert!(queued.is_empty());
    assert_eq!(
        pending,
        Pending::from([(
            "B",
            Intent {
                status: Status::Refresh,
                ..later["B"]
            }
        )])
    );

    // B's new edit needs its own observation and remains unresolved.
    observe_flags(
        &client,
        &listener,
        &mut pending,
        &mut queued,
        "latest",
        json!([
            {"id":"B","keywords":{}}
        ]),
    )
    .await;
    assert_eq!(pending, Pending::from([("B", later["B"])]));
    assert_eq!(
        write(&clock, &session, &mut pending, "latest").await,
        Err(Failure::Unavailable)
    );
}

#[test]
fn only_unambiguous_receipts_for_the_sent_revision_clear_intent() {
    let mut sent = flags();
    for change in sent.values_mut() {
        change.status = Status::Unknown;
    }
    let success = json!(["Email/set",{"accountId":"a","oldState":"before","newState":"after",
        "updated":{"A":null,"B":null}},"s0"]);
    for (path, bad) in [
        ("/1/accountId", json!("other")),
        ("/1/oldState", json!("wrong")),
        ("/1/updated", json!({"A":null,"extra":null})),
        ("/1/notUpdated", json!({"A":{"type":"forbidden"}})),
    ] {
        let mut reply = success.clone();
        reply[1]["notUpdated"] = Value::Null;
        *reply.pointer_mut(path).unwrap() = bad;
        let mut pending = sent.clone();
        settle(
            &mut pending,
            &sent,
            "before",
            serde_json::from_value(reply).unwrap(),
        );
        assert_eq!(pending, sent, "{path}");
    }
    let mut pending = sent.clone();
    let mut partial = success.clone();
    partial[1]["updated"] = json!({"A":null});
    settle(
        &mut pending,
        &sent,
        "before",
        serde_json::from_value(partial).unwrap(),
    );
    assert_eq!(pending, Pending::from([("B", sent["B"])]));
    pending.get_mut("B").unwrap().revision += 1;
    settle(
        &mut pending,
        &sent,
        "before",
        serde_json::from_value(success).unwrap(),
    );
    assert_eq!(pending["B"].revision, 2);
}

#[test]
fn missing_keywords_do_not_confirm_unread() {
    let mut pending = flags();
    for change in pending.values_mut() {
        change.status = Status::Refresh;
    }
    let original = pending.clone();
    let mut get = json!(["Email/get",{"accountId":"a","state":"fresh","list":[
        {"id":"A","keywords":{"$seen":true}},{"id":"B"}],"notFound":[]},"s0"]);
    assert!(
        reconcile(
            &mut pending,
            &original,
            serde_json::from_value(get.clone()).unwrap()
        )
        .is_none()
    );
    assert_eq!(pending, original);
    get[1]["list"][1]["keywords"] = json!({});
    assert!(
        reconcile(
            &mut pending,
            &original,
            serde_json::from_value(get).unwrap()
        )
        .is_some()
    );
    assert!(pending.is_empty());
}

#[tokio::test]
async fn preflight_refusal_keeps_the_original_queue() {
    let clock = LoginClock::default();
    for key in ["readOnly", "maxObjectsInSet", "maxSizeRequest"] {
        let (client, listener) = session_with(|s| {
            if key == "readOnly" {
                s["accounts"]["a"]["isReadOnly"] = json!(true);
            } else {
                s["capabilities"][CORE][key] = json!(1);
            }
        })
        .await;
        let session = client.session();
        let mut pending = flags();
        tokio::select! {
            biased;
            _ = listener.accept() => panic!("unexpected write for {key}"),
            result = write(&clock, &session,&mut pending,"before") => assert_eq!(result, Err(Failure::Unavailable)),
        }
        assert_eq!(pending, flags());
    }
}

#[test]
fn delayed_read_cannot_acknowledge_a_newer_revision_even_after_two_toggles() {
    let mut requested = flags();
    for intent in requested.values_mut() {
        intent.status = Status::Unknown;
    }
    let mut pending = requested.clone();
    pending.get_mut("A").unwrap().revision += 2;
    let newer = pending["A"];
    let get = json!(["Email/get",{"accountId":"a","state":"fresh","notFound":[],"list":[
        {"id":"B","keywords":{}},{"id":"A","keywords":{"$seen":true}}
    ]},"s0"]);
    for _ in 0..2 {
        reconcile(
            &mut pending,
            &requested,
            serde_json::from_value(get.clone()).unwrap(),
        )
        .unwrap();
        assert_eq!(pending, Pending::from([("A", newer)]));
    }
}

#[test]
fn incomplete_readback_keeps_the_whole_uncertain_batch() {
    let mut requested = flags();
    for intent in requested.values_mut() {
        intent.status = Status::Unknown;
    }
    for (path, bad) in [
        ("/1/accountId", json!("other")),
        ("/1/list/1/id", json!("A")),
        ("/1/list/1/id", json!("C")),
        ("/1/list/1/keywords", Value::Null),
        ("/1/list/1/keywords", json!({"$seen":false})),
        ("/1/notFound", json!(["B"])),
    ] {
        let mut get = json!(["Email/get",{"accountId":"a","state":"fresh","notFound":[],"list":[
            {"id":"A","keywords":{"$seen":true}},{"id":"B","keywords":{}}
        ]},"s0"]);
        *get.pointer_mut(path).unwrap() = bad;
        let mut pending = requested.clone();
        assert!(
            reconcile(
                &mut pending,
                &requested,
                serde_json::from_value(get).unwrap()
            )
            .is_none(),
            "{path}"
        );
        assert_eq!(pending, requested);
    }
}
