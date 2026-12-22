//! Synthetic HTTP trials for jmap-client 0.4.5. No provider or application store.
use aether_core::{Checkpoint, Scope};
use jmap_client::{
    URI,
    client::Client,
    core::{
        error::MethodErrorType,
        response::{MethodResponse, TaggedMethodResponse},
    },
    email::Property,
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    time::timeout,
};

const CORE: &str = "urn:ietf:params:jmap:core";
const MAIL: &str = "urn:ietf:params:jmap:mail";

// One connection per scripted response. Bound the wait even if the client never connects.
async fn serve(listener: &TcpListener, path: &str, body: &str, chunked: bool) -> Value {
    let response = if chunked {
        format!(
            "Transfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
            body.len()
        )
    } else {
        format!("Content-Length: {}\r\n\r\n{body}", body.len())
    };
    serve_wire(listener, path, &response, false).await
}

async fn serve_wire(
    listener: &TcpListener,
    path: &str,
    response: &str,
    wait_for_close: bool,
) -> Value {
    timeout(Duration::from_secs(5), async {
        let (socket, _) = listener.accept().await.unwrap();
        let mut peer = BufReader::new(socket);
        let mut line = String::new();
        peer.read_line(&mut line).await.unwrap();
        assert_eq!(line, format!("{path} HTTP/1.1\r\n"));
        let mut size = 0;
        loop {
            line.clear();
            assert_ne!(peer.read_line(&mut line).await.unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                size = value.trim().parse().unwrap();
            }
        }
        assert!(size <= 8192);
        let mut request = vec![0; size];
        peer.read_exact(&mut request).await.unwrap();
        peer.write_all(format!("HTTP/1.1 200 OK\r\nConnection: close\r\n{response}").as_bytes())
            .await
            .unwrap();
        if wait_for_close {
            // Withhold the rest of the body until the client rejects it.
            assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
        }
        if size == 0 {
            Value::Null
        } else {
            serde_json::from_slice(&request).unwrap()
        }
    })
    .await
    .unwrap()
}

async fn session() -> (Client, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let session = json!({
        "capabilities": {(CORE): {"maxSizeUpload":4096,"maxConcurrentUpload":1,
            "maxSizeRequest":8192,"maxConcurrentRequests":1,"maxCallsInRequest":3,
            "maxObjectsInGet":125,"maxObjectsInSet":125,"collationAlgorithms":[]}, (MAIL):{}},
        "accounts":{"a":{"name":"synthetic","isPersonal":true,"isReadOnly":false,
            "accountCapabilities":{(MAIL):{}}}},
        "primaryAccounts":{(MAIL):"a"}, "username":"synthetic", "state":"session",
        "apiUrl":format!("{url}/api"), "downloadUrl":format!("{url}/blob/{{accountId}}/{{blobId}}"),
        "uploadUrl":format!("{url}/upload/{{accountId}}"), "eventSourceUrl":format!("{url}/events")
    })
    .to_string();
    let connect = Client::new()
        .credentials("synthetic")
        .timeout(Duration::from_secs(3))
        .connect(&url);
    let (_, client) = tokio::join!(
        serve(&listener, "GET /.well-known/jmap", &session, false),
        connect
    );
    (client.unwrap(), listener)
}

async fn batch(
    client: &Client,
    listener: &TcpListener,
    replies: Value,
) -> Vec<TaggedMethodResponse> {
    let mut request = client.build().account_id("a");
    // The default includes capabilities absent from this session.
    assert!(request.using.contains(&URI::Submission));
    request.using = vec![URI::Core, URI::Mail];
    let changes = request.changes_email("before").max_changes(125);
    for ids in [changes.created_reference(), changes.updated_reference()] {
        request
            .get_email()
            .ids_ref(ids)
            .properties([Property::Id, Property::MailboxIds]);
    }
    let body = json!({"sessionState":"session","methodResponses":replies}).to_string();
    let (wire, received) = tokio::join!(serve(listener, "POST /api", &body, false), request.send());
    assert_eq!(wire["using"], json!([CORE, MAIL]));
    let calls = wire["methodCalls"].as_array().unwrap();
    assert_eq!(calls.len(), 3);
    assert_eq!(
        calls[0],
        json!(["Email/changes",{"accountId":"a","sinceState":"before","maxChanges":125},"s0"])
    );
    for (call, (path, id)) in calls[1..]
        .iter()
        .zip([("/created", "s1"), ("/updated", "s2")])
    {
        assert_eq!(call[2], id);
        assert_eq!(call[1]["properties"], json!(["id", "mailboxIds"]));
        assert_eq!(call[0], "Email/get");
        assert_eq!(call[1]["accountId"], "a");
        assert_eq!(
            call[1]["#ids"],
            json!({"resultOf":"s0","name":"Email/changes","path":path})
        );
    }
    received.unwrap().unwrap_method_responses()
}

// Model one atomic page. A partial response must leave even the deletions unapplied.
struct View {
    checkpoint: Checkpoint,
    inbox: BTreeSet<String>,
}

fn apply(
    current: &View,
    snapshot: &Checkpoint,
    replies: Vec<TaggedMethodResponse>,
) -> Option<View> {
    let [changes, created, updated]: [_; 3] = replies.try_into().ok()?;
    if [changes.call_id(), created.call_id(), updated.call_id()] != ["s0", "s1", "s2"] {
        return None;
    }
    let page = match changes.unwrap_method_response() {
        MethodResponse::Error(e) if e.error() == &MethodErrorType::CannotCalculateChanges => {
            return Some(View {
                checkpoint: current.checkpoint.advance(snapshot, None).ok()?,
                inbox: current.inbox.clone(),
            });
        }
        MethodResponse::ChangesEmail(page) => page,
        _ => return None,
    };
    if page.account_id() != "a"
        || Some(page.old_state()) != snapshot.cursor()
        || page.total_changes() > 125
    {
        return None;
    }
    let mut inbox = current.inbox.clone();
    for (reply, ids) in [(created, page.created()), (updated, page.updated())] {
        let get = reply.unwrap_get_email().ok()?;
        if get.account_id() != Some("a") || get.list().len() + get.not_found().len() != ids.len() {
            return None;
        }
        let mut missing: BTreeSet<_> = ids.iter().map(String::as_str).collect();
        for id in get.not_found() {
            // RFC 8620 §5.2 permits an ID in both updated and destroyed.
            if !missing.remove(id.as_str()) || !page.destroyed().contains(id) {
                return None;
            }
        }
        for email in get.list() {
            let id = email.id()?;
            let mailboxes = email.mailbox_ids();
            if !missing.remove(id)
                || mailboxes.is_empty()
                || page.destroyed().iter().any(|dead| dead == id)
            {
                return None;
            }
            if mailboxes.contains(&"inbox") {
                inbox.insert(id.to_owned());
            } else {
                inbox.remove(id);
            }
        }
    }
    for id in page.destroyed() {
        inbox.remove(id);
    }
    Some(View {
        checkpoint: current
            .checkpoint
            .advance(snapshot, Some(page.new_state().into()))
            .ok()?,
        inbox,
    })
}

#[tokio::test]
async fn partial_batch_replays_from_original_checkpoint() {
    let (client, listener) = session().await;
    let original = View {
        checkpoint: Checkpoint::restore(Scope { account: 1, id: 7 }, 1, Some("before".into())),
        inbox: BTreeSet::from(["A".into(), "B".into()]),
    };
    let snapshot = &original.checkpoint;
    let complete = json!([
        ["Email/changes",{"accountId":"a","oldState":"before","newState":"page","hasMoreChanges":true,
            "created":["C"],"updated":["B"],"destroyed":["A"]},"s0"],
        ["Email/get",{"accountId":"a","state":"later","list":[{"id":"C","mailboxIds":{"inbox":true}}],"notFound":[]},"s1"],
        ["Email/get",{"accountId":"a","state":"later","list":[{"id":"B","mailboxIds":{"archive":true}}],"notFound":[]},"s2"]
    ]);
    for (pointer, replacement) in [
        ("/2", json!(["error",{"type":"serverFail"},"s2"])),
        (
            "/2/1",
            json!({"accountId":"a","state":"later","list":[],"notFound":["B"]}),
        ),
        ("/0/1/accountId", json!("other")),
        ("/1/1/list/0/mailboxIds", json!({})),
        ("/1/1/accountId", json!("other")),
        ("/0/1/oldState", json!("wrong")),
        ("/2/1/list/0/id", json!("unexpected")),
        ("/2/2", json!("s1")),
    ] {
        let mut broken = complete.clone();
        *broken.pointer_mut(pointer).unwrap() = replacement;
        let replies = batch(&client, &listener, broken).await;
        assert!(apply(&original, snapshot, replies).is_none(), "{pointer}");
    }
    let next = apply(
        &original,
        snapshot,
        batch(&client, &listener, complete.clone()).await,
    )
    .unwrap();
    assert_eq!(next.checkpoint.cursor(), Some("page"));
    assert_eq!(next.inbox, BTreeSet::from(["C".into()]));
    let mut overlap = complete.clone();
    overlap[0][1]["updated"] = json!(["A", "B"]);
    overlap[2][1]["notFound"] = json!(["A"]);
    let replay = apply(
        &original,
        snapshot,
        batch(&client, &listener, overlap).await,
    )
    .unwrap();
    assert_eq!(replay.inbox, next.inbox);
    assert!(replay.checkpoint == next.checkpoint);
    let expired = json!([
        ["error",{"type":"cannotCalculateChanges"},"s0"],
        ["error",{"type":"invalidResultReference"},"s1"],
        ["error",{"type":"invalidResultReference"},"s2"]
    ]);
    assert!(
        apply(
            &next,
            snapshot,
            batch(&client, &listener, expired.clone()).await
        )
        .is_none()
    );
    let reset = apply(
        &original,
        snapshot,
        batch(&client, &listener, expired).await,
    )
    .unwrap();
    assert_eq!(reset.checkpoint.cursor(), None);
    assert_eq!(reset.inbox, original.inbox);
    assert!(apply(&reset, snapshot, batch(&client, &listener, complete).await).is_none());
}

#[tokio::test]
async fn download_buffers_past_local_limit_even_without_content_length() {
    let (client, listener) = session().await;
    const LIMIT: usize = 64 * 1024;
    let body = "x".repeat(LIMIT + 1);
    for chunked in [false, true] {
        let (_, result) = tokio::join!(
            serve(&listener, "GET /blob/a/b", &body, chunked),
            client.download("b")
        );
        assert_eq!(result.unwrap().len(), LIMIT + 1);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Failure {
    UnexpectedResponse,
    TooLarge,
    Interrupted,
    Write,
}

// Only hand back the private sink after clean EOF. The limit covers body bytes.
async fn bounded<W: tokio::io::AsyncWrite + Unpin>(
    mut response: reqwest::Response,
    limit: usize,
    mut stage: W,
) -> Result<(W, usize), Failure> {
    if response.status() != reqwest::StatusCode::OK
        || response
            .headers()
            .contains_key(reqwest::header::CONTENT_ENCODING)
    {
        return Err(Failure::UnexpectedResponse);
    }
    match response.content_length() {
        Some(len) if len > limit as u64 => return Err(Failure::TooLarge),
        // On HTTP/1 a close alone cannot distinguish completion from a broken connection.
        None if response.version() != reqwest::Version::HTTP_2
            && !response
                .headers()
                .get(reqwest::header::TRANSFER_ENCODING)
                .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"chunked")) =>
        {
            return Err(Failure::UnexpectedResponse);
        }
        _ => {}
    }
    let mut received = 0;
    while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Interrupted)? {
        if chunk.len() > limit - received {
            return Err(Failure::TooLarge);
        }
        stage.write_all(&chunk).await.map_err(|_| Failure::Write)?;
        received += chunk.len();
    }
    stage.flush().await.map_err(|_| Failure::Write)?;
    Ok((stage, received))
}

fn transport() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap()
}

#[tokio::test]
async fn blob_stops_before_oversized_body_finishes() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = transport();
    let url = format!("http://{}/blob/a/b", listener.local_addr().unwrap());
    const LIMIT: usize = 64 * 1024;
    let chunk = format!("{LIMIT:x}\r\n{}\r\n", "x".repeat(LIMIT));
    let chunked = format!("Transfer-Encoding: chunked\r\n\r\n{chunk}");
    for (wire, wait, expected) in [
        (format!("{chunked}0\r\n\r\n"), false, Ok(LIMIT)),
        (
            format!("Content-Length: {}\r\n\r\n", LIMIT + 1),
            true,
            Err(Failure::TooLarge),
        ),
        (format!("{chunked}1\r\ny\r\n"), true, Err(Failure::TooLarge)),
        (
            "Content-Length: 12\r\n\r\nshort".into(),
            false,
            Err(Failure::Interrupted),
        ),
        (chunked, false, Err(Failure::Interrupted)),
        (
            "\r\nambiguous".into(),
            false,
            Err(Failure::UnexpectedResponse),
        ),
        (
            "Content-Encoding: gzip\r\nContent-Length: 1\r\n\r\nx".into(),
            false,
            Err(Failure::UnexpectedResponse),
        ),
    ] {
        let read = async {
            let response = client.get(&url).send().await.unwrap();
            bounded(response, LIMIT, tokio::io::sink())
                .await
                .map(|(_, n)| n)
        };
        let (_, outcome) = tokio::join!(serve_wire(&listener, "GET /blob/a/b", &wire, wait), read);
        assert_eq!(outcome, expected);
    }
}

#[tokio::test]
async fn failed_staging_stops_the_download() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/blob/a/b", listener.local_addr().unwrap());
    let read = async {
        let response = transport().get(url).send().await.unwrap();
        let (stage, consumer) = tokio::io::duplex(1);
        drop(consumer);
        bounded(response, 12, stage).await
    };
    let (_, result) = tokio::join!(
        serve_wire(
            &listener,
            "GET /blob/a/b",
            "Content-Length: 12\r\n\r\npartial",
            true
        ),
        read
    );
    assert!(matches!(result, Err(Failure::Write)));
}

#[tokio::test]
async fn json_requires_complete_bounded_body_before_decoding() {
    use jmap_client::core::response::Response;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = transport();
    let url = format!("http://{}/api", listener.local_addr().unwrap());
    let body = json!({"sessionState":"session","methodResponses":[["Core/echo",{"ok":true},"s0"]]})
        .to_string();
    let prefix = format!(
        "Transfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n",
        body.len()
    );
    for (end, expected) in [
        ("0\r\n\r\n", Ok(())),
        ("1\r\n \r\n0\r\n\r\n", Err(Failure::TooLarge)),
        ("", Err(Failure::Interrupted)),
    ] {
        let wire = format!("{prefix}{end}");
        let read = async {
            let response = client
                .post(&url)
                .header("Content-Type", "application/json")
                .body(
                    json!({"using":[CORE],"methodCalls":[["Core/echo",{"ok":true},"s0"]]})
                        .to_string(),
                )
                .send()
                .await
                .unwrap();
            let (bytes, _) = bounded(response, body.len(), Vec::new()).await?;
            let decoded: Response<TaggedMethodResponse> =
                serde_json::from_slice(&bytes).map_err(|_| Failure::UnexpectedResponse)?;
            assert_eq!(decoded.method_responses()[0].call_id(), "s0");
            Ok(())
        };
        let (_, outcome) = tokio::join!(serve_wire(&listener, "POST /api", &wire, false), read);
        assert_eq!(outcome, expected);
    }
}
