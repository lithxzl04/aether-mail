//! JMAP submission through the daemon's priority queue and the encrypted recipient ledger.
use super::*;
use crate::{
    outbox::{self, Step, since_1970},
    session::{
        Closed, Session,
        tests::{PASS, pass, profile},
    },
};
use aether_storage::{
    Outgoing,
    RecipientState::{self, *},
    Store,
};

const MESSAGE: &str = "Message-ID: <out@example.test>\r\nFrom: sender@example.test\r\nTo: to@example.test\r\nDate: Tue, 22 Dec 2026 09:00:00 +0000\r\n\r\nsynthetic\r\n";
const SENDER: &str = "sender@example.test";
const RECIPIENTS: [&str; 2] = ["bcc@example.test", "to@example.test"];

fn capable() -> Value {
    let mut doc = session(3);
    doc["capabilities"][SUBMISSION] = json!({});
    doc["accounts"]["a"]["accountCapabilities"][SUBMISSION] = json!({});
    doc["capabilities"][CORE]["maxSizeUpload"] = json!(8192);
    doc["capabilities"][CORE]["maxConcurrentUpload"] = json!(1);
    doc["uploadUrl"] = json!("/upload/{accountId}");
    doc
}

fn records(method: &str, list: Value) -> Value {
    reply(method, json!({"state":"current","notFound":[],"list":list}))
}

fn query(method: &str, keys: &[&str]) -> Value {
    reply(method, json!({"ids":keys,"position":0,"total":keys.len()}))
}

fn prepare() -> Vec<Value> {
    vec![
        capable(),
        records("Identity/get", json!([{"id":"me","email":SENDER}])),
        records(
            "Mailbox/get",
            json!([{"id":"D","role":"drafts"},{"id":"S","role":"sent"}]),
        ),
        json!({"accountId":"a","blobId":"blob","type":"message/rfc822","size":MESSAGE.len()}),
        query("Email/query", &[]),
        reply(
            "Email/import",
            json!({"newState":"draft","created":{"out":{"id":"M","blobId":"stored","size":MESSAGE.len()}}}),
        ),
    ]
}

fn sent() -> Value {
    let mut response = reply(
        "EmailSubmission/set",
        json!({"created":{"out":{"id":"ok"}},"newState":"done"}),
    );
    // The implicit move to Sent can fail independently of delivery.
    response["methodResponses"]
        .as_array_mut()
        .unwrap()
        .push(json!(["Email/set",{
        "accountId":"a","notUpdated":{"M":{"type":"forbidden"}}
    },"0"]));
    response
}

fn envelope() -> Value {
    json!({"mailFrom":{"email":SENDER},"rcptTo":[{"email":RECIPIENTS[0]},{"email":RECIPIENTS[1]}]})
}

async fn enqueue(bench: &Bench, account: u64, message: &'static str) {
    bench
        .db(account)
        .ask(move |store| {
            store.queue(
                account,
                &Outgoing {
                    id: [1; 16],
                    sender: SENDER,
                    recipients: &RECIPIENTS,
                    message: message.as_bytes(),
                },
                0,
            )
        })
        .await
        .unwrap();
}

async fn attempt(
    bench: &Bench,
    account: u64,
    script: Vec<Value>,
    state: RecipientState,
) -> Vec<Value> {
    attempt_step(bench, account, script, state).await.1
}

async fn attempt_step(
    bench: &Bench,
    account: u64,
    script: Vec<Value>,
    state: RecipientState,
) -> (Step, Vec<Value>) {
    enqueue(bench, account, MESSAGE).await;
    let (mut transport, server) = peer(script).await;
    let step = outbox::send_one(account, &mut transport, &bench.outbox()).await;
    assert!(matches!(step, Step::Attempted(_) | Step::Failed(_)));
    let calls = server.await.unwrap();
    bench
        .db(account)
        .ask(move |s| {
            let recipients = &s.outbox(account)?[0].recipients;
            assert_eq!(recipients.len(), 2);
            for status in recipients {
                assert_eq!(status.state, state);
                assert_eq!(status.attempts, 1);
                assert!(!status.sending);
            }
            if state != Deferred {
                assert!(s.claim_submission(account, i64::MAX as u64)?.is_none());
            }
            Ok(())
        })
        .await
        .unwrap();
    (step, calls)
}

#[test]
fn frozen_bytes_and_only_claimed_envelope_recipients_reach_submission() {
    let bench = Bench::new();
    run(async {
        let mut script = prepare();
        script.push(sent());
        let calls = attempt(&bench, 1, script, Accepted).await;
        assert_eq!(calls[2], json!(["upload", MESSAGE]));
        assert_eq!(
            calls[3][1]["filter"]["header"],
            json!(["Message-ID", "<out@example.test>"])
        );
        assert_eq!(
            calls[4][1]["emails"]["out"],
            json!({"blobId":"blob","mailboxIds":{"D":true},"keywords":{"$draft":true}})
        );
        assert_eq!(calls[5][0], "EmailSubmission/set");
        assert_eq!(
            calls[5][1]["create"]["out"],
            json!({"emailId":"M","identityId":"me","envelope":envelope()})
        );
        assert_eq!(
            calls[5][1]["onSuccessUpdateEmail"]["#out"],
            json!({"mailboxIds/D":null,"mailboxIds/S":true,"keywords/$draft":null,"keywords/$seen":true})
        );
        // A canceled To address still appears in the frozen header. Only the Bcc is due.
        enqueue(&bench, 5, MESSAGE).await;
        bench
            .db(5)
            .ask(|s| {
                s.resolve_recipients(
                    5,
                    [1; 16],
                    &[RECIPIENTS[1]],
                    aether_storage::Resolution::Cancel,
                    0,
                )
            })
            .await
            .unwrap();
        let mut script = prepare();
        script.push(sent());
        let (mut transport, server) = peer(script).await;
        outbox::send_one(5, &mut transport, &bench.outbox()).await;
        let calls = server.await.unwrap();
        assert_eq!(
            calls[5][1]["create"]["out"]["envelope"]["rcptTo"],
            json!([{"email":RECIPIENTS[0]}])
        );
        let refusal = |why: &str| json!({"out":{"type":why}});
        for (account, answer, state) in [
            (
                2,
                json!({"newState":"same","notCreated":refusal("forbiddenFrom")}),
                Refused,
            ),
            // Without its state a refusal is as clear, as at Stalwart. A success is not.
            (
                4,
                json!({"notCreated":refusal("invalidRecipients")}),
                Refused,
            ),
            (6, json!({"created":{"out":{"id":"ok"}}}), Unknown),
        ] {
            let mut script = prepare();
            script.push(reply("EmailSubmission/set", answer));
            attempt(&bench, account, script, state).await;
        }
    });
}

#[test]
fn rate_limits_pause_the_login_and_only_a_definite_rejection_can_retry() {
    let bench = Bench::new();
    run(async {
        let rejection = reply(
            "EmailSubmission/set",
            json!({"newState":"same","notCreated":{"out":{"type":"rateLimit"}}}),
        );
        let error = reply("error", json!({"type":"rateLimit"}));
        for (account, response, state) in [(1, rejection, Deferred), (2, error, Unknown)] {
            enqueue(&bench, account, MESSAGE).await;
            let mut script = prepare();
            script.push(response);
            let (mut transport, server) = peer(script).await;
            let step = outbox::send_one(account, &mut transport, &bench.outbox()).await;
            assert!(matches!(step, Step::Failed(Failure::Paused(_))));
            server.await.unwrap();
            bench
                .db(account)
                .ask(move |store| {
                    for recipient in &store.outbox(account)?[0].recipients {
                        assert_eq!(recipient.state, state);
                    }
                    Ok(())
                })
                .await
                .unwrap();
        }
    });
}

#[test]
fn lost_submission_needs_specific_positive_evidence_and_never_replays() {
    let bench = Bench::new();
    run(async {
        for (account, case, expected) in [
            (1, "found", Accepted),
            (2, "missing", Unknown),
            (3, "wrong-recipient", Unknown),
            (4, "wrong-account", Unknown),
            (5, "canceled", Unknown),
            (6, "wrong-email", Unknown),
        ] {
            let mut script = prepare();
            script.push(json!("HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{"));
            script.push(capable());
            if case == "missing" {
                script.push(query("EmailSubmission/query", &[]));
            } else {
                script.push(query("EmailSubmission/query", &["receipt"]));
                let mut row = json!({"id":"receipt","emailId":"M","identityId":"me","undoStatus":"final","envelope":envelope()});
                match case {
                    "wrong-recipient" => {
                        row["envelope"]["rcptTo"][0]["email"] = json!("other@example.test")
                    }
                    "canceled" => row["undoStatus"] = json!("canceled"),
                    "wrong-email" => row["emailId"] = json!("other"),
                    _ => {}
                }
                let mut answer = records("EmailSubmission/get", json!([row]));
                if case == "wrong-account" {
                    answer["methodResponses"][0][1]["accountId"] = json!("other");
                }
                script.push(answer);
            }
            let calls = attempt(&bench, account, script, expected).await;
            assert_eq!(
                calls
                    .iter()
                    .filter(|call| call[0] == "EmailSubmission/set")
                    .count(),
                1
            );
            assert_eq!(calls[6][0], "EmailSubmission/query");
            assert_eq!(
                calls[6][1]["filter"],
                json!({"emailIds":["M"],"identityIds":["me"]})
            );
        }
        // Another account is the primary one by the time of the check. The same ids would name
        // something else there, so it is not asked.
        enqueue(&bench, 7, MESSAGE).await;
        let mut other = capable();
        other["primaryAccounts"][MAIL] = json!("b");
        other["accounts"]["b"] = other["accounts"]["a"].clone();
        let mut script = prepare();
        script.push(json!("HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{"));
        script.push(other);
        let (mut transport, server) = peer(script).await;
        let step = outbox::send_one(7, &mut transport, &bench.outbox()).await;
        assert!(matches!(step, Step::Failed(Failure::AccessLost)));
        server.await.unwrap();
        let state = |s: &mut Store| Ok(s.outbox(7)?[0].recipients[0].state);
        assert_eq!(bench.db(7).ask(state).await.unwrap(), Unknown);
    });
}

#[test]
fn only_an_exact_draft_is_reused_and_a_submitted_one_stops_the_attempt() {
    let bench = Bench::new();
    run(async {
        let draft = |id: &str, blob: &str| json!({"id":id,"blobId":blob,"mailboxIds":{"D":true},"keywords":{"$draft":true}});
        let mut moved = draft("one", "blob");
        moved["mailboxIds"] = json!({"S":true});
        let mut finished = draft("one", "blob");
        finished["keywords"] = json!({});
        // The server's limit is three messages per request, so "four" is never compared.
        let many = ["one", "two", "three", "four"];
        for (account, found, rows, submitted) in [
            (1, &many[..1], json!([draft("one", "blob")]), "one"),
            (2, &many[..1], json!([draft("one", "other")]), "M"),
            (
                3,
                &many[..2],
                json!([draft("two", "blob"), draft("one", "other")]),
                "two",
            ),
            (
                4,
                &many[..2],
                json!([draft("one", "other"), draft("two", "third")]),
                "M",
            ),
            (
                5,
                &many[..],
                json!([draft("one", "1"), draft("two", "2"), draft("three", "3")]),
                "M",
            ),
            (6, &many[..1], json!([moved]), "M"),
            (7, &many[..1], json!([finished]), "M"),
        ] {
            let mut script = prepare();
            let import = script.pop().unwrap();
            script.pop();
            script.push(query("Email/query", found));
            script.push(query("EmailSubmission/query", &[]));
            script.push(records("Email/get", rows));
            if submitted == "M" {
                script.push(import);
            }
            script.push(sent());
            let calls = attempt(&bench, account, script, Accepted).await;
            // No draft may have been submitted before, whether or not it is compared.
            assert_eq!(calls[4][1]["filter"], json!({"emailIds":found}));
            assert_eq!(calls[5][1]["ids"], json!(found[..found.len().min(3)]));
            let imports = calls.iter().filter(|call| call[0] == "Email/import");
            assert_eq!(imports.count(), usize::from(submitted == "M"));
            let last = calls.last().unwrap();
            assert_eq!(last[1]["create"]["out"]["emailId"], submitted);
        }
    });
}

#[test]
fn an_attempt_without_a_safe_draft_submits_nothing() {
    let bench = Bench::new();
    run(async {
        let found = || query("Email/query", &["one", "two"]);
        let unsent = || query("EmailSubmission/query", &[]);
        let row = |id: &str, blob: &str| json!([{"id":id,"blobId":blob,"mailboxIds":{"D":true},"keywords":{"$draft":true}}]);
        let mut crowded = found();
        crowded["methodResponses"][0][1]["total"] = json!(65);
        // RFC 8621 §4.8 lets a server refuse a second message with the same Message-ID.
        let refused = reply(
            "Email/import",
            json!({"newState":"same","notCreated":{"out":{"type":"alreadyExists","existingId":"one"}}}),
        );
        for (account, answers) in [
            (1, vec![found(), query("EmailSubmission/query", &["prior"])]),
            (2, vec![crowded]),
            (
                3,
                vec![found(), unsent(), records("Email/get", row("else", "blob"))],
            ),
            (
                5,
                vec![
                    found(),
                    unsent(),
                    records("Email/get", row("one", "other")),
                    refused,
                ],
            ),
        ] {
            let mut script = prepare();
            script.truncate(4);
            let last = answers.last().unwrap()["methodResponses"][0][0].clone();
            script.extend(answers);
            let (step, calls) = attempt_step(&bench, account, script, Deferred).await;
            // Going on would find no server, which defers too but is another failure.
            assert!(matches!(step, Step::Failed(Failure::Protocol)));
            assert_eq!(calls.last().unwrap()[0], last);
        }
        // The server changed the message while it stored it.
        let mut script = prepare();
        let import = script.last_mut().unwrap();
        import["methodResponses"][0][1]["created"]["out"]["size"] = json!(MESSAGE.len() + 1);
        let calls = attempt(&bench, 4, script, Deferred).await;
        assert_eq!(calls.last().unwrap()[0], "Email/import");
    });
}

#[test]
fn upload_requires_a_safe_destination_and_a_message_without_bcc() {
    let bench = Bench::new();
    run(async {
        let mut remote = capable();
        remote["uploadUrl"] = json!("https://other.invalid/{accountId}");
        let mut small = capable();
        small["capabilities"][CORE]["maxSizeUpload"] = json!(1);
        for (account, doc, state) in [
            (1, remote, Deferred),
            (2, small, Refused),
            (3, session(3), Deferred),
        ] {
            assert!(attempt(&bench, account, vec![doc], state).await.is_empty());
        }
        enqueue(
            &bench,
            4,
            "Message-ID: <x@example.test>\r\nbCc: bcc@example.test\r\n\r\nbody",
        )
        .await;
        let (mut transport, server) = peer(vec![]).await;
        outbox::send_one(4, &mut transport, &bench.outbox()).await;
        server.await.unwrap();
        bench
            .db(4)
            .ask(|s| {
                assert_eq!(s.outbox(4)?[0].recipients[0].state, Refused);
                Ok(())
            })
            .await
            .unwrap();
    });
}

#[test]
fn a_submission_pause_survives_restart_and_holds_sync_before_the_next_claim() {
    let (_tmp, dir, _) = profile();
    let mut store = Store::unlock(&dir, PASS).unwrap();
    for id in [1, 2] {
        store
            .queue(
                1,
                &Outgoing {
                    id: [id; 16],
                    sender: SENDER,
                    recipients: &RECIPIENTS,
                    message: MESSAGE.as_bytes(),
                },
                0,
            )
            .unwrap();
    }
    drop(store);
    run(async {
        let mut script = prepare();
        script.push(json!("HTTP/1.1 503 Busy\r\nRetry-After: 120\r\n\r\n"));
        let (port, server) = serve(script).await;
        tokio::task::spawn_blocking(move || {
            for _ in 0..2 {
                let adapter = || jmap("localhost", port, false);
                let session = Session::unlock(dir.clone(), pass(), |_, tasks| {
                    let mailbox = adapter();
                    let sender = mailbox.sender();
                    tasks.share(1, mailbox, sender);
                    Ok(())
                })
                .unwrap();
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                while session.status().get() != "unlocked 1=paused" {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "account did not pause"
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(matches!(session.lock().unwrap(), Closed::Locked));
                let store = Store::unlock(&dir, PASS).unwrap();
                let left = store.pause(1, since_1970()).unwrap().unwrap();
                let asked = Duration::from_secs(120);
                assert!(left <= asked && left > asked - Duration::from_secs(30));
                let ledger = store.outbox(1).unwrap();
                assert_eq!(ledger[0].recipients[0].state, Unknown);
                assert_eq!(ledger[1].recipients[0].attempts, 0);
            }
        })
        .await
        .unwrap();
        assert_eq!(
            server.await.unwrap().last().unwrap()[0],
            "EmailSubmission/set"
        );
    });
}
