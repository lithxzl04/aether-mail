//! Scripted HTTP peers for the JMAP adapter. The first two tests also run the daemon's
//! sync driver and storage thread, so a wrong cursor or a repeated write is observable.
use super::{Bench, run};
use crate::mailbox::{
    Failure, Mailbox, Mutation, Position, Refusal, Stop, Written, jmap::Jmap, round,
};
use aether_storage::{Operation, Page};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    task::JoinHandle,
    time::timeout,
};

mod submission;

const CORE: &str = "urn:ietf:params:jmap:core";
const MAIL: &str = "urn:ietf:params:jmap:mail";
const SUBMISSION: &str = "urn:ietf:params:jmap:submission";

fn session(limit: usize) -> Value {
    json!({"state":"session","apiUrl":"/api","capabilities":{
        (CORE):{"maxSizeRequest":8192,"maxObjectsInGet":limit,"maxObjectsInSet":1,
        "maxConcurrentRequests":1,"maxCallsInRequest":1}, (MAIL):{}},
        "accounts":{"a":{"accountCapabilities":{(MAIL):{}},"isReadOnly":false}}})
}

fn reply(name: &str, mut args: Value) -> Value {
    if name != "error" {
        args["accountId"] = json!("a");
    }
    json!({"sessionState":"session","methodResponses":[[name,args,"0"]]})
}

fn get(list: Value) -> Value {
    reply(
        "Email/get",
        json!({"state":"later","list":list,"notFound":[]}),
    )
}

fn delta(old: &str, new: &str, created: &[&str], updated: &[&str], destroyed: &[&str]) -> Value {
    reply(
        "Email/changes",
        json!({"oldState":old,"newState":new,"hasMoreChanges":false,
        "created":created,"updated":updated,"destroyed":destroyed}),
    )
}

// One connection per response, as in experiments/protocols/tests/jmap.rs. Strings are raw
// HTTP replies, including deliberate truncation. Keep the requests for assertions.
async fn peer(script: Vec<Value>) -> (Jmap, JoinHandle<Vec<Value>>) {
    let (port, server) = serve(script).await;
    (Jmap::loopback(port, "a"), server)
}

async fn serve(script: Vec<Value>) -> (u16, JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        timeout(Duration::from_secs(10), async {
            let mut calls = vec![];
            for mut answer in script {
                let (socket, _) = listener.accept().await.unwrap();
                let mut conn = BufReader::new(socket);
                let mut line = String::new();
                conn.read_line(&mut line).await.unwrap();
                let discovery = line == "GET /.well-known/jmap HTTP/1.1\r\n";
                let upload = line == "POST /upload/a HTTP/1.1\r\n";
                if !discovery && !upload {
                    assert_eq!(line, "POST /api HTTP/1.1\r\n");
                }
                let mut length = 0;
                let mut mime = false;
                loop {
                    line.clear();
                    assert_ne!(conn.read_line(&mut line).await.unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    mime |= line
                        .trim()
                        .eq_ignore_ascii_case("content-type: message/rfc822");
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap();
                    }
                }
                if !discovery {
                    assert!((1..=8192).contains(&length));
                    let mut body = vec![0; length];
                    conn.read_exact(&mut body).await.unwrap();
                    if upload {
                        assert!(mime);
                        calls.push(json!(["upload", String::from_utf8(body).unwrap()]));
                    } else {
                        let mut request: Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(request["methodCalls"].as_array().unwrap().len(), 1);
                        let call = request["methodCalls"][0].take();
                        let method = call[0].as_str().unwrap();
                        let using =
                            if method.starts_with("EmailSubmission/") || method == "Identity/get" {
                                json!([CORE, MAIL, SUBMISSION])
                            } else {
                                json!([CORE, MAIL])
                            };
                        assert_eq!(request["using"], using);
                        assert_eq!(call[1]["accountId"], "a");
                        assert_eq!(call[2], "0");
                        calls.push(call);
                    }
                }
                if answer["apiUrl"] == "/api" {
                    answer["apiUrl"] = json!(format!("http://{addr}/api"));
                }
                if answer["uploadUrl"] == "/upload/{accountId}" {
                    answer["uploadUrl"] = json!(format!("http://{addr}/upload/{{accountId}}"));
                }
                let raw = match answer {
                    Value::String(raw) => raw,
                    _ => {
                        let body = answer.to_string();
                        let len = body.len();
                        let head = "HTTP/1.1 200 OK\r\nConnection: close";
                        format!("{head}\r\nContent-Length: {len}\r\n\r\n{body}")
                    }
                };
                conn.write_all(raw.as_bytes()).await.unwrap();
            }
            calls
        })
        .await
        .unwrap()
    });
    (addr.port(), server)
}

fn mail(key: &str) -> Value {
    json!({"id":key,"subject":"synthetic","preview":key,"keywords":{},"mailboxIds":{"inbox":true}})
}

#[test]
fn interrupted_scan_resumes_by_anchor_and_commits_only_complete_deltas() {
    let bench = Bench::new();
    let db = bench.db(1);
    run(async {
        let scope = db.ask(|store| store.bind(1, "a")).await.unwrap();
        let mut start = get(json!([]));
        start["methodResponses"][0][1]["state"] = json!("s:0");
        let mut invalid = get(json!([mail("C")]));
        invalid["methodResponses"][0][1]["accountId"] = json!("other");
        let mut missing = get(json!([]));
        missing["methodResponses"][0][1]["notFound"] = json!(["C"]);
        let mut partial = delta("s:0", "s1", &["C"], &["A"], &["B"]);
        partial["methodResponses"][0][1]["hasMoreChanges"] = json!(true);
        let (mut jmap, server) = peer(vec![
            session(3),
            start,
            reply(
                "Email/query",
                json!({"ids":["A","B"],"position":0,"limit":2}),
            ),
            get(json!([mail("B"), mail("A")])),
            json!("HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n{"),
            session(3),
            reply("Email/query", json!({"ids":[],"position":2})),
            partial.clone(),
            invalid,
            session(3),
            partial,
            missing,
            get(json!([{"id":"A","keywords":{"$seen":true},"mailboxIds":{"archive":true}}])),
            delta("s1", "s2", &["C"], &["C"], &["C"]),
        ])
        .await;
        assert_eq!(
            round(&db, &mut jmap).await,
            Err(Stop::Server(Failure::Interrupted))
        );
        db.ask(move |s| {
            assert_eq!(s.continuation(scope)?.as_deref(), Some("B:s:0"));
            assert!(s.search(scope, "synthetic")?.is_empty());
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(
            round(&db, &mut jmap).await,
            Err(Stop::Server(Failure::Protocol))
        );
        db.ask(move |s| {
            assert_eq!(s.checkpoint(scope)?.cursor(), Some("s:0"));
            assert!(s.marks(scope, "a/B")?.is_some());
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(round(&db, &mut jmap).await.unwrap(), "synced@4");
        db.ask(move |s| {
            assert_eq!(s.checkpoint(scope)?.cursor(), Some("s2"));
            assert_eq!(s.search(scope, "synthetic")?, ["a/A"]);
            let marks = s.marks(scope, "a/A")?.unwrap();
            assert!(marks.flags.contains("$seen") && marks.mailboxes.contains("archive"));
            Ok(())
        })
        .await
        .unwrap();
        let calls = server.await.unwrap();
        assert_eq!(calls[0][1]["ids"], json!([]));
        for i in [3, 4] {
            assert_eq!(calls[i][1]["anchor"], "B");
            assert_eq!(calls[i][1]["anchorOffset"], 1);
        }
        assert_eq!(calls[5][1]["sinceState"], "s:0");
        assert_eq!(calls[5], calls[7]);
        assert_eq!(calls[10][1]["sinceState"], "s1");
        assert_eq!(
            calls[9][1]["properties"],
            json!(["id", "keywords", "mailboxIds"])
        );
    });
}

#[test]
fn lost_receipt_is_read_back_before_the_next_flag_write() {
    let bench = Bench::new();
    let db = bench.db(1);
    run(async {
        let scope = db
            .ask(|s| {
                let scope = s.bind(1, "a")?;
                let base = s.apply(&s.checkpoint(scope)?, Page::Complete("s1".into()), &[])?;
                for (n, payload) in ["+$seen a/A", "-$seen a/A", "+x/y~z a/B"]
                    .iter()
                    .enumerate()
                {
                    s.enqueue(
                        &base,
                        &Operation {
                            id: [n as u8; 16],
                            payload: payload.as_bytes().to_vec(),
                        },
                    )?;
                }
                Ok(scope)
            })
            .await
            .unwrap();
        let (mut jmap, server) = peer(vec![
            session(3),
            json!("HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{"),
            session(3),
            get(json!([{"id":"A","mailboxIds":{"inbox":true},"keywords":{"$seen":true}}])),
            reply("Email/set", json!({"newState":"s3","updated":{"A":null}})),
            reply(
                "Email/set",
                json!({"newState":"s3","notUpdated":{"B":{"type":"forbidden"}}}),
            ),
            delta("s1", "s3", &[], &[], &[]),
        ])
        .await;
        assert_eq!(round(&db, &mut jmap).await.unwrap(), "synced@2,refused-1");
        db.ask(move |s| {
            assert!(s.outstanding(scope)?.is_none());
            assert_eq!(s.refused(scope)?[0].1, Refusal::Forbidden);
            Ok(())
        })
        .await
        .unwrap();
        let calls = server.await.unwrap();
        assert_eq!(calls[0][1]["update"], json!({"A":{"keywords/$seen":true}}));
        assert_eq!(calls[1][0], "Email/get");
        assert_eq!(calls[2][1]["update"], json!({"A":{"keywords/$seen":null}}));
        assert_eq!(
            calls[3][1]["update"],
            json!({"B":{"keywords/x~1y~0z":true}})
        );
        assert_eq!(calls[4][1]["sinceState"], "s1");
    });
}

#[test]
fn a_new_session_restarts_the_page_once_with_the_original_cursor() {
    run(async {
        let mut changed = get(json!([mail("A")]));
        changed["sessionState"] = json!("different");
        let mut first = delta("old", "partial", &["A"], &[], &[]);
        first["methodResponses"][0][1]["hasMoreChanges"] = json!(true);
        let (mut jmap, server) = peer(vec![
            session(3),
            first,
            changed.clone(),
            session(1),
            delta("old", "new", &[], &[], &["B"]),
        ])
        .await;
        let page = jmap.page("a", Position::Since("old"), 3).await.unwrap();
        assert_eq!(page.changes.len(), 1);
        assert_eq!(page.changes[0].0, "a/B");
        let calls = server.await.unwrap();
        assert_eq!(calls[0][1]["maxChanges"], 3);
        assert_eq!(calls[2][1]["maxChanges"], 1);
        assert_eq!(calls[2][1]["sinceState"], "old");

        let mut removed = session(3);
        removed["accounts"] = json!({});
        let (mut jmap, server) = peer(vec![
            session(3),
            delta("old", "partial", &["A"], &[], &[]),
            changed,
            removed,
        ])
        .await;
        assert_eq!(
            jmap.page("a", Position::Since("old"), 3).await.err(),
            Some(Failure::AccessLost)
        );
        assert_eq!(server.await.unwrap().len(), 2);

        let mut stale = delta("old", "new", &[], &[], &[]);
        stale["sessionState"] = json!("different");
        let (mut jmap, server) = peer(vec![session(3), stale.clone(), session(3), stale]).await;
        assert_eq!(
            jmap.page("a", Position::Since("old"), 3).await.err(),
            Some(Failure::Interrupted)
        );
        assert_eq!(server.await.unwrap().len(), 2);
    });
}

#[test]
fn expired_positions_and_invalid_or_repeating_pages_are_not_committable() {
    use Failure::{Expired, Protocol};
    let since = Position::Since("old");
    let resume = Position::Resume("A:old");
    run(async {
        for (from, body, expected) in [
            (
                resume,
                reply("error", json!({"type":"anchorNotFound"})),
                Expired,
            ),
            (
                since,
                reply("error", json!({"type":"cannotCalculateChanges"})),
                Expired,
            ),
            (
                resume,
                reply("Email/query", json!({"ids":["A"],"position":1})),
                Protocol,
            ),
            (since, delta("old", "old", &[], &[], &["A"]), Protocol),
            (since, delta("wrong", "new", &[], &[], &[]), Protocol),
            (since, delta("old", "new", &[], &[], &["A", "A"]), Protocol),
            (
                since,
                delta("old", "new", &["A", "B"], &["C"], &["D"]),
                Protocol,
            ),
        ] {
            let (mut jmap, server) = peer(vec![session(3), body]).await;
            assert_eq!(jmap.page("a", from, 3).await.err(), Some(expected));
            server.await.unwrap();
        }
        for list in [json!([]), json!([mail("Z")]), json!([mail("A"), mail("A")])] {
            let (mut jmap, server) = peer(vec![
                session(3),
                delta("old", "new", &["A"], &[], &[]),
                get(list),
            ])
            .await;
            assert_eq!(jmap.page("a", since, 3).await.err(), Some(Protocol));
            server.await.unwrap();
        }
    });
}

#[test]
fn a_server_cycling_between_two_cursors_cannot_hold_a_round_forever() {
    use crate::mailbox::jmap::PAGES_PER_ROUND;
    run(async {
        let mut script = vec![session(1)];
        let mut cursor = "a";
        for _ in 0..PAGES_PER_ROUND {
            let next = if cursor == "a" { "b" } else { "a" };
            let mut answer = delta(cursor, next, &[], &[], &[]);
            answer["methodResponses"][0][1]["hasMoreChanges"] = json!(true);
            script.push(answer);
            cursor = next;
        }
        script.push(delta(cursor, cursor, &[], &[], &[]));
        let (mut jmap, server) = peer(script).await;
        let mut cursor = "a".to_owned();
        for _ in 0..PAGES_PER_ROUND {
            let page = jmap.page("a", Position::Since(&cursor), 1).await.unwrap();
            let super::Coverage::Delta {
                cursor: next,
                more: true,
            } = page.coverage
            else {
                panic!("expected another delta");
            };
            cursor = next;
        }
        let from = Position::Since(&cursor);
        assert_eq!(
            jmap.page("a", from, 1).await.err(),
            Some(Failure::Interrupted)
        );
        jmap.folders().await.unwrap();
        jmap.page("a", from, 1).await.unwrap();
        assert_eq!(server.await.unwrap().len(), PAGES_PER_ROUND + 1);
    });
}

#[test]
fn discovery_rejects_unsafe_destinations_and_invalid_bodies() {
    let mut remote = session(3);
    remote["apiUrl"] = json!("https://other.invalid/api");
    run(async {
        for response in [
            remote,
            session(0),
            json!(
                "HTTP/1.1 302 Found\r\nLocation: http://other.invalid/\r\nContent-Length: 0\r\n\r\n"
            ),
            json!("HTTP/1.1 200 OK\r\nContent-Length: 1048577\r\n\r\n"),
        ] {
            let (mut jmap, server) = peer(vec![response]).await;
            assert_eq!(jmap.folders().await, Err(Failure::Protocol));
            assert!(server.await.unwrap().is_empty());
        }
        // A valid JSON document at the cap, then one extra byte of whitespace.
        for extra in [0, 1] {
            let mut body = delta("a", "b", &[], &[], &[]).to_string();
            body.push_str(&" ".repeat((1 << 20) + extra - body.len()));
            let raw = format!(
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
                body.len()
            );
            let (mut jmap, server) = peer(vec![session(1), json!(raw)]).await;
            let page = jmap.page("a", Position::Since("a"), 1).await;
            assert_eq!(page.err(), (extra == 1).then_some(Failure::Protocol));
            server.await.unwrap();
        }
    });
}

#[test]
fn only_a_matched_receipt_settles_a_write_and_server_pauses_survive_parsing() {
    let change = Mutation {
        id: "a/A".into(),
        flag: "$seen".into(),
        on: true,
    };
    run(async {
        for (response, expected) in [
            (
                reply("Email/set", json!({"newState":"s","updated":{"B":null}})),
                Written::Unknown,
            ),
            (
                reply(
                    "Email/set",
                    json!({"newState":"s","updated":{"A":null},"notUpdated":{"A":{"type":"notFound"}}}),
                ),
                Written::Unknown,
            ),
            (
                reply("error", json!({"type":"stateMismatch"})),
                Written::Refused(Refusal::Conflict),
            ),
            (
                json!(
                    "HTTP/1.1 429 Busy\r\nRetry-After: Thu, 31 Dec 2099 23:59:59 GMT\r\nDate: Thu, 31 Dec 2099 23:59:50 GMT\r\n\r\n"
                ),
                Written::NotSent(Failure::Paused(Some(Duration::from_secs(9)))),
            ),
            (
                json!("HTTP/1.1 503 Busy\r\nRetry-After: 7\r\nRetry-After: 8\r\n\r\n"),
                Written::NotSent(Failure::Paused(None)),
            ),
        ] {
            let (mut jmap, server) = peer(vec![session(3), response]).await;
            assert_eq!(jmap.write("a", &change).await, expected);
            assert_eq!(server.await.unwrap().len(), 1);
        }
    });
}
