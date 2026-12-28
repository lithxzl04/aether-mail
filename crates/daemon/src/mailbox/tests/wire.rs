//! Scripted HTTPS peers for the JMAP adapter. The first two tests also run the daemon's
//! sync driver and storage thread, so a wrong cursor or a repeated write is observable.
use super::{Bench, round, run};
use crate::{
    mailbox::{
        ANSWER_LIMIT, Body, Failure, File, Goal, Item, LABEL, Mailbox, Move, Mutation, PIECE,
        Parts, Piece, Position, Refusal, Stop, Written,
        jmap::{Jmap, REPLY, download, endpoint, unix},
    },
    tls::{
        CONNECT_LIMIT,
        tests::{serving, trusting},
    },
    writing::Letterhead,
};
use aether_storage::{Attachment, Operation, Page, Server};
use reqwest::Url;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
    time::timeout,
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};
use zeroize::Zeroizing;

mod events;
mod submission;

const CORE: &str = "urn:ietf:params:jmap:core";
const MAIL: &str = "urn:ietf:params:jmap:mail";
const SUBMISSION: &str = "urn:ietf:params:jmap:submission";
const BLOB: &str = "urn:ietf:params:jmap:blob";
/// The user `me` with the password `synthetic password`.
pub(super) const BASIC: &str = "Basic bWU6c3ludGhldGljIHBhc3N3b3Jk";
const DISCOVER: &str = "GET /.well-known/jmap";

/// The test certificate is for localhost only.
fn jmap(host: &str, port: u16, token: bool) -> Jmap {
    let server = Server {
        host: host.into(),
        port,
        starttls: false,
        user: "me".into(),
    };
    let secret = Zeroizing::new("synthetic password".into());
    Jmap::new(trusting(), server, secret, token)
}

pub(super) fn session(limit: usize) -> Value {
    json!({"state":"session","apiUrl":"/api","capabilities":{
        (CORE):{"maxSizeRequest":8192,"maxObjectsInGet":limit,"maxObjectsInSet":1,
        "maxConcurrentRequests":1,"maxCallsInRequest":1}, (MAIL):{}},
        "primaryAccounts":{(MAIL):"a"},
        "accounts":{"a":{"accountCapabilities":{(MAIL):{}},"isReadOnly":false}}})
}

fn redirect(to: &str) -> Value {
    json!(format!(
        "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    ))
}

const REFUSED: &str = "HTTP/1.1 401 No\r\nContent-Length: 0\r\n\r\n";

pub(super) fn reply(name: &str, mut args: Value) -> Value {
    if name != "error" {
        args["accountId"] = json!("a");
    }
    json!({"sessionState":"session","methodResponses":[[name,args,"0"]]})
}

pub(super) fn get(list: Value) -> Value {
    reply(
        "Email/get",
        json!({"state":"later","list":list,"notFound":[]}),
    )
}

pub(super) fn delta(
    old: &str,
    new: &str,
    created: &[&str],
    updated: &[&str],
    destroyed: &[&str],
) -> Value {
    reply(
        "Email/changes",
        json!({"oldState":old,"newState":new,"hasMoreChanges":false,
        "created":created,"updated":updated,"destroyed":destroyed}),
    )
}

type Connection = BufReader<TlsStream<TcpStream>>;

pub(super) async fn accept(listener: &TcpListener) -> Connection {
    let (socket, _) = listener.accept().await.unwrap();
    BufReader::new(TlsAcceptor::from(serving()).accept(socket).await.unwrap())
}

pub(super) struct Request {
    /// Method and path.
    line: String,
    pub(super) login: String,
    mime: bool,
    body: Vec<u8>,
}

/// `None` once the client has closed the connection.
pub(super) async fn receive(conn: &mut Connection) -> Option<Request> {
    let mut line = String::new();
    // Dropping the client ends the connection without a TLS goodbye.
    if conn.read_line(&mut line).await.unwrap_or(0) == 0 {
        return None;
    }
    let mut request = Request {
        line: line.strip_suffix(" HTTP/1.1\r\n").unwrap().to_owned(),
        login: String::new(),
        mime: false,
        body: vec![],
    };
    loop {
        line.clear();
        assert_ne!(conn.read_line(&mut line).await.unwrap(), 0);
        let Some((name, value)) = line.trim_end().split_once(": ") else {
            assert_eq!(line, "\r\n");
            break;
        };
        match name.to_ascii_lowercase().as_str() {
            "authorization" => request.login = value.to_owned(),
            "content-type" => request.mime = value == "message/rfc822",
            "content-length" => request.body = vec![0; value.parse().unwrap()],
            _ => {}
        }
    }
    assert!(request.body.len() <= 8192);
    conn.read_exact(&mut request.body).await.unwrap();
    Some(request)
}

pub(super) async fn answer(conn: &mut Connection, answer: Value, close: bool) {
    let raw = match answer {
        Value::String(raw) => raw,
        _ => {
            let body = answer.to_string();
            let len = body.len();
            let close = if close { "Connection: close\r\n" } else { "" };
            format!("HTTP/1.1 200 OK\r\n{close}Content-Length: {len}\r\n\r\n{body}")
        }
    };
    conn.write_all(raw.as_bytes()).await.unwrap();
    // TLS can hold back what the socket did not take at once.
    conn.flush().await.unwrap();
}

// One connection per response, as in experiments/protocols/tests/jmap.rs. Strings are raw
// HTTP replies, including deliberate truncation. Keep the requests for assertions.
async fn peer(script: Vec<Value>) -> (Jmap, JoinHandle<Vec<Value>>) {
    let (port, server) = serve(script).await;
    (jmap("localhost", port, false), server)
}

async fn serve(script: Vec<Value>) -> (u16, JoinHandle<Vec<Value>>) {
    serve_as(BASIC, script).await
}

pub(super) async fn serve_as(
    login: &'static str,
    script: Vec<Value>,
) -> (u16, JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        timeout(Duration::from_secs(30), async {
            let mut calls = vec![];
            for response in script {
                let mut conn = accept(&listener).await;
                let request = receive(&mut conn).await.unwrap();
                assert_eq!(request.login, login);
                match request.line.as_str() {
                    DISCOVER => {}
                    "POST /upload/a" => {
                        assert!(request.mime);
                        calls.push(json!(["upload", String::from_utf8(request.body).unwrap()]));
                    }
                    "POST /api" => {
                        let mut request: Value = serde_json::from_slice(&request.body).unwrap();
                        assert_eq!(request["methodCalls"].as_array().unwrap().len(), 1);
                        let call = request["methodCalls"][0].take();
                        let method = call[0].as_str().unwrap();
                        let using =
                            if method.starts_with("EmailSubmission/") || method == "Identity/get" {
                                json!([CORE, MAIL, SUBMISSION])
                            } else if method == "Blob/get" {
                                json!([CORE, MAIL, BLOB])
                            } else {
                                json!([CORE, MAIL])
                            };
                        assert_eq!(request["using"], using);
                        assert_eq!(call[1]["accountId"], "a");
                        assert_eq!(call[2], "0");
                        calls.push(call);
                    }
                    // Where a redirect led.
                    other => calls.push(json!(other)),
                }
                answer(&mut conn, response, true).await;
            }
            calls
        })
        .await
        .unwrap()
    });
    (port, server)
}

pub(super) fn names() -> Value {
    reply(
        "Mailbox/get",
        json!({"state":"m","notFound":[],"list":[{"id":"inbox","name":"Inbox","role":"inbox"},
        {"id":"archive","name":"Old mail","role":null}]}),
    )
}

pub(super) fn mail(key: &str) -> Value {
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
            names(),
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
        assert_eq!(calls[0][0], "Mailbox/get");
        assert_eq!(calls[1][1]["ids"], json!([]));
        for i in [4, 5] {
            assert_eq!(calls[i][1]["anchor"], "B");
            assert_eq!(calls[i][1]["anchorOffset"], 1);
        }
        assert_eq!(calls[6][1]["sinceState"], "s:0");
        assert_eq!(calls[6], calls[8]);
        assert_eq!(calls[11][1]["sinceState"], "s1");
        assert_eq!(
            calls[10][1]["properties"],
            json!(["id", "keywords", "mailboxIds"])
        );
    });
}

/// The sender, subject and time of a message that the server describes like this.
async fn envelope(from: Value, subject: Value, received: Value) -> (String, String, i64) {
    let mut message = mail("A");
    message["from"] = from;
    message["subject"] = subject;
    message["receivedAt"] = received;
    let script = vec![
        session(3),
        delta("old", "new", &["A"], &[], &[]),
        get(json!([message])),
    ];
    let (mut jmap, server) = peer(script).await;
    let mut page = jmap.page("a", Position::Since("old"), 3).await.unwrap();
    let calls = server.await.unwrap();
    let asked = json!([
        "id",
        "keywords",
        "mailboxIds",
        "subject",
        "preview",
        "from",
        "receivedAt"
    ]);
    assert_eq!(calls[1][1]["properties"], asked);
    let (_, Item::Put(_, found, _)) = page.changes.remove(0) else {
        panic!("expected a message");
    };
    (found.sender, found.subject, found.received)
}

#[test]
fn a_message_brings_its_sender_subject_and_time() {
    run(async {
        let time = json!("2026-12-22T09:00:00Z");
        let from = json!([{"name":"Jürgen","email":"j@example.test"}, {"name":null,"email":"b@example.test"},
            {"name":" ","email":"c@example.test"}]);
        let found = envelope(from, json!("Größe"), time.clone()).await;
        let sender = "Jürgen <j@example.test>, b@example.test, c@example.test";
        assert_eq!(found, (sender.into(), "Größe".into(), 1_797_930_000));

        // The server decodes names, and with them what has no place in a line.
        let from = json!([{"name":"a\r\nb","email":"j@example.test"}]);
        let found = envelope(from, json!("one\u{0}two\n"), json!(null)).await;
        assert_eq!(found, ("a  b <j@example.test>".into(), "one two".into(), 0));
        // The message counts even without them.
        let blank = (String::new(), String::new(), 0);
        for from in [json!(null), json!("x"), json!([]), json!([{"name":"x"}, 7])] {
            let found = envelope(from, json!(null), json!("yesterday")).await;
            assert_eq!(found, blank);
        }
        // Not even the fields have to be there.
        let bare = json!({"id":"A","keywords":{},"mailboxIds":{"inbox":true}});
        let script = vec![
            session(3),
            delta("old", "new", &["A"], &[], &[]),
            get(json!([bare])),
        ];
        let (mut jmap, server) = peer(script).await;
        let mut page = jmap.page("a", Position::Since("old"), 3).await.unwrap();
        let (_, Item::Put(text, found, _)) = page.changes.remove(0) else {
            panic!("expected a message");
        };
        let found = (found.sender, found.subject, found.received);
        assert_eq!((text.trim(), found), ("", blank));
        server.await.unwrap();
        // Neither may be longer than the daemon accepts, nor end inside a letter.
        let long = "ü".repeat(LABEL);
        let from = json!([{"email":format!("x{long}")}]);
        let (sender, subject, _) = envelope(from, json!(long), time).await;
        assert_eq!((sender.len(), subject.len()), (LABEL - 1, LABEL));
    });
}

#[test]
fn the_text_of_messages_is_fetched_in_parts() {
    run(async {
        let part = |id: &str, kind: &str| json!({"partId":id,"type":kind,"name":null,"size":9});
        let value = |text: &str, cut: bool| json!({"value":text,"isTruncated":cut});
        let one = json!({
            "id":"A",
            "bodyValues":{"1":value("plain", false), "2":value("<p>rich", true), "4":value("x", false)},
            "textBody":[part("1", "text/plain"), part("3", "image/png"), part("9", "text/plain")],
            "htmlBody":[part("2", "TEXT/HTML"), part("4", "text/plain")],
            "attachments":[{"partId":null,"type":"image/png","name":"a.png","size":7}, {"size":-1}],
            "messageId":["old@b", "id@b"], "references":["r@b", 7], "inReplyTo":null,
            "replyTo":[{"name":"L","email":"l@b.test"}, {"name":"x"}],
            "from":[{"name":null,"email":"a@b.test"}], "to":"nobody", "cc":[{"email":"c@b.test"}],
        });
        // Only HTML, and a server that says next to nothing.
        let two = json!({"id":"B", "bodyValues":{"1":value("<b>x", false)},
            "textBody":[part("1", "text/html")], "htmlBody":[part("1", "text/html")]});
        let script = vec![
            session(2),
            get(json!([two, one])),
            reply(
                "Email/get",
                json!({"state":"s", "list":[{"id":"D"}], "notFound":["C"]}),
            ),
            get(json!([mail("Z")])),
        ];
        let (mut jmap, server) = peer(script).await;
        let ids = ["a/A", "a/B", "a/C", "a/D"].map(str::to_owned);
        let found = jmap.bodies("a", &ids, 99).await.unwrap();
        let file = |name: &str, kind: &str, size| Attachment {
            name: name.into(),
            kind: kind.into(),
            size: Some(size),
        };
        let expected = [
            (
                "a/B",
                Parts {
                    text: vec![("<b>x".into(), true)],
                    html: vec!["<b>x".into()],
                    ..Parts::default()
                },
            ),
            (
                "a/A",
                Parts {
                    text: vec![("plain".into(), false)],
                    html: vec!["<p>rich".into()],
                    attachments: vec![
                        file("a.png", "image/png", 7),
                        file("", "", 0),
                        // Between the texts, where Aether does not show it.
                        file("", "image/png", 9),
                    ],
                    cut: true,
                    head: Box::new(Letterhead {
                        id: Some("id@b".into()),
                        references: vec!["r@b".into()],
                        in_reply_to: vec![],
                        reply_to: vec![("L".into(), "l@b.test".into())],
                        from: vec![(String::new(), "a@b.test".into())],
                        to: vec![],
                        cc: vec![(String::new(), "c@b.test".into())],
                    }),
                },
            ),
            ("a/D", Parts::default()),
        ];
        let expected = expected.map(|(id, parts)| (id.to_owned(), Body::Parts(parts)));
        assert_eq!(found, expected);
        // Another message than the one that was asked for.
        let other = jmap.bodies("a", &ids[..1], 99).await;
        assert_eq!(other, Err(Failure::Protocol));
        let calls = server.await.unwrap();
        assert_eq!(calls[0][1]["ids"], json!(["A", "B"]));
        assert_eq!(calls[1][1]["ids"], json!(["C", "D"]));
        assert_eq!(calls[0][1]["maxBodyValueBytes"], 99);
        assert_eq!(calls[0][1]["fetchHTMLBodyValues"], true);
        let asked = calls[0][1]["properties"].as_array().unwrap();
        for name in [
            "messageId",
            "references",
            "inReplyTo",
            "replyTo",
            "from",
            "to",
            "cc",
        ] {
            assert!(asked.contains(&json!(name)), "{name}");
        }
    });
}

#[test]
fn a_file_comes_in_pieces_through_the_usual_address() {
    run(async {
        let mut blobs = session(9);
        blobs["capabilities"][BLOB] = json!({});
        blobs["accounts"]["a"]["accountCapabilities"][BLOB] = json!({});
        let blob = |id: &str, data: &str, size: u64| {
            let found = json!({"id":id,"data:asBase64":data,"size":size});
            reply("Blob/get", json!({"list":[found],"notFound":[]}))
        };
        let part = |blob: &str, size| json!({"blobId":blob,"type":"A/B","name":"c\u{202e}","size":size,"cid":"p@example.test"});
        let long = "QUJD".repeat(PIECE / 3) + "QQ==";
        let size = PIECE as u64 + 2;
        let gone = json!({"list":[],"notFound":["B1"]});
        let script = vec![
            blobs,
            get(
                json!([{"id":"M", "attachments":[part("B1", json!(size)), part("B/2", json!(1)),
                {"partId":"3","type":"x/y","name":null,"size":4}],
                "textBody":[{"partId":"1","blobId":"T","type":"text/plain","size":1}]}]),
            ),
            reply("Email/get", json!({"state":"s","list":[],"notFound":["M"]})),
            blob("B1", &long, size),
            blob("B1", "QkM=", size),
            // Too little, another file, and signs that do not belong there.
            blob("B1", "QUI=", size - 1),
            blob("B2", "QUI=", 2),
            blob("B1", "Q?I=", 2),
            reply("Blob/get", gone),
        ];
        let (mut jmap, server) = peer(script).await;
        let files = jmap.files("a", "a/M").await.unwrap().unwrap();
        let [
            File {
                attachment,
                cid,
                part,
                most,
            },
        ] = &files[..]
        else {
            panic!("{files:?}");
        };
        assert_eq!((&*attachment.name, &*attachment.kind), ("c", "a/b"));
        assert_eq!(cid.as_deref(), Some("p@example.test"));
        assert_eq!((&**part, *most, attachment.size), ("B1", size, Some(size)));
        assert_eq!(jmap.files("a", "a/M").await, Ok(None));
        let first = jmap.piece("a", "a/M", part, 0).await.unwrap().unwrap();
        assert_eq!((first.bytes.len(), first.next), (PIECE, Some(PIECE as u64)));
        let last = jmap.piece("a", "a/M", part, PIECE as u64).await;
        let bytes = b"BC".to_vec();
        assert_eq!(
            last,
            Ok(Some(Piece {
                bytes,
                next: None,
                damaged: false
            }))
        );
        for _ in 0..3 {
            let wrong = jmap.piece("a", "a/M", part, 0).await;
            assert_eq!(wrong, Err(Failure::Protocol));
        }
        assert_eq!(jmap.piece("a", "a/M", part, 0).await, Ok(None));
        assert_eq!(
            jmap.piece("a", "a/M", "../B1", 0).await,
            Err(Failure::Protocol)
        );
        let calls = server.await.unwrap();
        let properties = json!(["id", "textBody", "htmlBody", "attachments"]);
        assert_eq!(calls[0][1]["properties"], properties);
        assert_eq!(calls[3][1]["offset"], PIECE);
        assert_eq!(calls[3][1]["length"], PIECE);
        assert_eq!(calls[3][1]["ids"], json!(["B1"]));
    });
}

#[test]
fn a_download_is_read_bit_by_bit_and_starts_again_if_it_breaks() {
    run(async {
        let mut old = session(9);
        old["downloadUrl"] = json!("/get/{accountId}/{blobId}/{name}?accept={type}");
        let text: String = (0..PIECE * 3)
            .map(|n| char::from(b'a' + (n % 23) as u8))
            .collect();
        let http = |length: usize, body: &str| {
            let head = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length:";
            json!(format!("{head} {length}\r\n\r\n{body}"))
        };
        let length = text.len();
        let gone = "HTTP/1.1 404 No\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";
        let script = vec![
            old,
            // Ends early, in the third piece.
            http(length, &text[..PIECE * 2 + 9]),
            http(length, &text),
            json!(gone),
        ];
        let (mut jmap, server) = peer(script).await;
        let (mut from, mut found, mut broken, mut empty) = (0, Vec::new(), 0, 0);
        loop {
            match jmap.piece("a", "a/M", "B1", from).await {
                Err(failure) => {
                    assert_eq!(failure, Failure::Interrupted);
                    // Without a disconnect, which would only add another session.
                    broken += 1;
                }
                Ok(piece) => {
                    let piece = piece.unwrap();
                    assert!(piece.bytes.len() <= PIECE);
                    empty += usize::from(piece.bytes.is_empty());
                    found.extend(piece.bytes);
                    match piece.next {
                        Some(next) => from = next,
                        None => break,
                    }
                }
            }
        }
        assert!(found == text.as_bytes());
        // What was there before the break is read again in more than one step.
        assert_eq!(broken, 1);
        assert!(empty >= 1, "{empty}");
        assert_eq!(jmap.piece("a", "a/M", "B1", 0).await, Ok(None));
        let address = "GET /get/a/B1/attachment?accept=application%2Foctet-stream";
        assert_eq!(server.await.unwrap(), [address; 3]);
    });
}

#[test]
fn only_a_fastmail_account_downloads_from_fastmail_s_other_domain() {
    let url = |text: &str| Url::parse(text).unwrap();
    let allowed = |home: &str, value: &str| {
        let home = url(home);
        download(&home, &home, value).is_ok()
    };
    let files = "https://www.fastmailusercontent.com/jmap/download/a/b";
    for home in ["https://api.fastmail.com/", "https://fastmail.com/"] {
        assert!(allowed(home, files));
        assert!(allowed(home, "https://phl-www.fastmailusercontent.com/x"));
        assert!(allowed(home, "https://fastmailusercontent.com:443/x"));
        for wrong in [
            "http://www.fastmailusercontent.com/x",
            "https://www.fastmailusercontent.com:8443/x",
            "https://me@www.fastmailusercontent.com/x",
            "https://www.fastmailusercontent.com/x#y",
            "https://evilfastmailusercontent.com/x",
            "https://fastmailusercontent.com.evil.test/x",
            "https://other.test/x",
        ] {
            assert!(!allowed(home, wrong), "{wrong}");
        }
        // The rest of the login still stays at home.
        assert_eq!(
            endpoint(&url(home), &url(home), files),
            Err(Failure::Protocol)
        );
    }
    assert!(allowed("https://api.fastmail.com/", "/download/a"));
    for home in [
        "https://mail.example.test/",
        "https://notfastmail.com/",
        "https://fastmail.com.evil.test/",
        "https://www.fastmailusercontent.com.evil.test/",
    ] {
        assert!(!allowed(home, files), "{home}");
    }
}

#[test]
fn dates_are_read_exactly_or_not_at_all() {
    for (date, seconds) in [
        ("1970-01-01T00:00:00Z", 0),
        ("1969-12-31T23:59:59Z", -1),
        ("2000-02-29T23:59:59Z", 951_868_799),
        ("2014-10-30T06:12:00.123Z", 1_414_649_520),
        ("2027-01-01T00:00:00Z", 1_798_761_600),
        ("2100-03-01T00:00:00Z", 4_107_542_400),
        ("0001-01-01T00:00:00Z", -62_135_596_800),
    ] {
        assert_eq!(unix(date), Some(seconds), "{date}");
    }
    for date in [
        "",
        "Z",
        "2014-10-30T06:12:00",
        "2014-10-30T06:12:00+01:00",
        "2014-10-30 06:12:00Z",
        "2014-13-30T06:12:00Z",
        "2014-00-30T06:12:00Z",
        "2014-10-32T06:12:00Z",
        "2014-10-30T24:12:00Z",
        "2014-10-30T06:60:00Z",
        "2014-10-30T06:12:61Z",
        "2014-10-30T06:12Z",
        "2014-10-30T06:12:00:00Z",
        "+014-10-30T06:12:00Z",
        "2014-1-30T06:12:00Z",
    ] {
        assert_eq!(unix(date), None, "{date}");
    }
}

#[test]
fn mailboxes_are_named_once_and_again_for_an_unknown_one() {
    run(async {
        let mut elsewhere = mail("B");
        elsewhere["mailboxIds"] = json!({"new":true});
        let too_many = reply("error", json!({"type":"requestTooLarge"}));
        let careless = reply(
            "Mailbox/get",
            json!({"state":"m","list":[{"id":"bad id","name":"x"},{"id":"x"},
            {"id":"new","name":"New","role":7}, "x"]}),
        );
        let (mut jmap, server) = peer(vec![
            session(3),
            names(),
            delta("1", "2", &["A"], &[], &[]),
            get(json!([mail("A")])),
            delta("2", "3", &["B"], &[], &[]),
            get(json!([elsewhere.clone()])),
            too_many,
            delta("3", "4", &["B"], &[], &[]),
            get(json!([elsewhere])),
            careless,
            session(3),
            json!(REFUSED),
        ])
        .await;
        let mut shown = Vec::new();
        for state in ["1", "2", "3", "4"] {
            // The second call finds nothing new to ask for.
            for _ in 0..2 {
                let places = jmap.mailboxes("a").await.unwrap();
                shown.extend(places.into_iter().map(|p| (p.remote, p.name, p.role)));
                shown.push((state.into(), String::new(), None));
            }
            if state != "4" {
                jmap.page("a", Position::Since(state), 3).await.unwrap();
            }
        }
        shown.retain(|(remote, name, _)| !name.is_empty() || remote == "4");
        let name = |id: &str, name: &str, role: Option<&str>| {
            (id.to_owned(), name.to_owned(), role.map(str::to_owned))
        };
        let end = || name("4", "", None);
        assert_eq!(
            shown,
            [
                name("inbox", "Inbox", Some("inbox")),
                name("archive", "Old mail", None),
                name("new", "New", None),
                end(),
                end(),
            ]
        );
        // Other failures end the round like those of any request.
        let mut fresh = jmap.sender();
        assert_eq!(fresh.mailboxes("a").await, Err(Failure::LoginRefused));
        assert_eq!(server.await.unwrap().len(), 10);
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
            names(),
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
        assert_eq!(calls[1][1]["update"], json!({"A":{"keywords/$seen":true}}));
        assert_eq!(calls[2][0], "Email/get");
        assert_eq!(calls[3][1]["update"], json!({"A":{"keywords/$seen":null}}));
        assert_eq!(
            calls[4][1]["update"],
            json!({"B":{"keywords/x~1y~0z":true}})
        );
        assert_eq!(calls[5][1]["sinceState"], "s1");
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
            redirect("https://other.invalid/"),
            redirect("http://localhost/"),
            // The port of the script is never this one.
            redirect("https://localhost:1/"),
            json!("HTTP/1.1 302 Found\r\nContent-Length: 0\r\n\r\n"),
            json!(
                "HTTP/1.1 302 Found\r\nLocation: /a\r\nLocation: /b\r\nContent-Length: 0\r\n\r\n"
            ),
            json!(format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                REPLY + 1
            )),
        ] {
            let (mut jmap, server) = peer(vec![response]).await;
            assert_eq!(jmap.folders().await, Err(Failure::Protocol));
            assert!(server.await.unwrap().is_empty());
        }
        // A valid JSON document at the cap, then one extra byte of whitespace.
        for extra in [0, 1] {
            let mut body = delta("a", "b", &[], &[], &[]).to_string();
            body.push_str(&" ".repeat(REPLY + extra - body.len()));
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

#[test]
fn the_login_only_goes_to_the_account_s_host_and_below() {
    let url = |text: &str| Url::parse(text).unwrap();
    let home = url("https://mail.example.test/.well-known/jmap");
    let base = url("https://eu.mail.example.test/session/doc");
    let resolved = |value: &str| endpoint(&home, &base, value).map(String::from);
    for (value, expected) in [
        (
            "https://mail.example.test/api",
            "https://mail.example.test/api",
        ),
        (
            "https://MAIL.example.test:443/api",
            "https://mail.example.test/api",
        ),
        (
            "https://a.b.mail.example.test/",
            "https://a.b.mail.example.test/",
        ),
        ("/api", "https://eu.mail.example.test/api"),
        ("api?x=1", "https://eu.mail.example.test/session/api?x=1"),
        // Looks like user info for another host, but the host ends at the backslash.
        (
            "https://mail.example.test\\@other.test/",
            "https://mail.example.test/@other.test/",
        ),
    ] {
        assert_eq!(resolved(value).as_deref(), Ok(expected), "{value}");
    }
    for value in [
        "https://evil-mail.example.test/",
        "https://evilmail.example.test/",
        "https://example.test/",
        "https://mail.example.test.evil.test/",
        "https://mail.example.test:8443/",
        "http://mail.example.test/",
        "http://mail.example.test:443/",
        "//other.test/",
        "https://me@mail.example.test/",
        "https://:secret@mail.example.test/",
        "https://mail.example.test@other.test/",
        "https://mail.example.test/#part",
        "https://",
        "data:,x",
    ] {
        assert_eq!(resolved(value), Err(Failure::Protocol), "{value}");
    }
    // An address has no subdomains, and a port other than 443 has to be kept.
    let home = url("https://127.0.0.1:8443/");
    let allowed = |value: &str| endpoint(&home, &home, value).is_ok();
    assert!(allowed("/api") && allowed("https://127.0.0.1:8443/api"));
    assert!(!allowed("https://1.127.0.0.1:8443/") && !allowed("https://127.0.0.1/"));
    assert!(!allowed("https://localhost:8443/"));
}

#[test]
fn redirects_are_followed_up_to_a_limit_and_move_relative_addresses() {
    run(async {
        // Only right if it is resolved against where the session was found.
        let mut found = session(3);
        found["apiUrl"] = json!("api");
        let (mut jmap, server) = peer(vec![
            redirect("/one/two"),
            redirect("three"),
            redirect("/session"),
            found,
            delta("old", "new", &[], &[], &[]),
        ])
        .await;
        assert_eq!(jmap.folders().await.unwrap(), ["a"]);
        jmap.page("a", Position::Since("old"), 3).await.unwrap();
        let calls = server.await.unwrap();
        let path = ["GET /one/two", "GET /one/three", "GET /session"];
        assert_eq!(calls[..3], path);
        assert_eq!(calls[3][0], "Email/changes");

        let (mut jmap, server) = peer(vec![redirect("/.well-known/jmap"); 4]).await;
        assert_eq!(jmap.folders().await, Err(Failure::Protocol));
        server.await.unwrap();
    });
}

#[test]
fn a_token_is_sent_as_bearer() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut jmap = jmap("localhost", listener.local_addr().unwrap().port(), true);
        let server = tokio::spawn(async move {
            let mut conn = accept(&listener).await;
            let request = receive(&mut conn).await.unwrap();
            answer(&mut conn, session(3), true).await;
            request.login
        });
        assert_eq!(jmap.folders().await.unwrap(), ["a"]);
        assert_eq!(server.await.unwrap(), "Bearer synthetic password");
    });
}

#[test]
fn a_refused_login_is_not_repeated() {
    let change = Mutation {
        id: "a/A".into(),
        flag: "$seen".into(),
        on: true,
    };
    run(async {
        let bench = Bench::new();
        // Another request would find nobody and end as interrupted.
        let (mut jmap, server) = peer(vec![json!(REFUSED)]).await;
        let refused = Err(Stop::Server(Failure::LoginRefused));
        assert_eq!(round(&bench.db(1), &mut jmap).await, refused);
        server.await.unwrap();
        // The secret was changed during a session.
        let (mut jmap, server) = peer(vec![session(3), json!(REFUSED)]).await;
        assert_eq!(round(&bench.db(1), &mut jmap).await, refused);
        server.await.unwrap();
        let (mut jmap, server) = peer(vec![session(3), json!(REFUSED)]).await;
        let written = jmap.write("a", &change).await;
        assert_eq!(written, Written::NotSent(Failure::LoginRefused));
        server.await.unwrap();
    });
}

#[test]
fn the_primary_account_is_used_and_may_change_between_sessions() {
    run(async {
        for (primary, expected) in [
            (json!({}), Failure::AccessLost),
            (json!({(CORE):"a"}), Failure::AccessLost),
            (json!({(MAIL):"unknown"}), Failure::AccessLost),
            (json!({(MAIL):"a/b"}), Failure::Protocol),
        ] {
            let mut doc = session(3);
            doc["primaryAccounts"] = primary;
            let (mut jmap, server) = peer(vec![doc]).await;
            assert_eq!(jmap.folders().await, Err(expected));
            server.await.unwrap();
        }
        let mut other = session(3);
        other["primaryAccounts"][MAIL] = json!("b");
        other["accounts"]["b"] = other["accounts"]["a"].clone();
        let (mut jmap, server) = peer(vec![session(3), other]).await;
        assert_eq!(jmap.folders().await.unwrap(), ["a"]);
        jmap.disconnect();
        let page = jmap.page("a", Position::Start, 3).await;
        assert_eq!(page.err(), Some(Failure::AccessLost));
        assert_eq!(jmap.folders().await.unwrap(), ["b"]);
        server.await.unwrap();
    });
}

#[test]
fn a_server_without_a_trusted_certificate_never_gets_the_login() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        // The certificate is for another name.
        let mut jmap = jmap("127.0.0.1", listener.local_addr().unwrap().port(), false);
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            // The client may be gone before or after the handshake looks complete here.
            match TlsAcceptor::from(serving()).accept(socket).await {
                Ok(stream) => receive(&mut BufReader::new(stream)).await.is_none(),
                Err(_) => true,
            }
        });
        assert_eq!(jmap.folders().await, Err(Failure::Untrusted));
        assert!(server.await.unwrap(), "the server was asked");
    });
}

#[test]
fn a_session_kept_from_the_last_round_is_not_trusted_to_be_alive() {
    let change = Mutation {
        id: "a/A".into(),
        flag: "$seen".into(),
        on: true,
    };
    let since = Position::Since("s");
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut jmap = jmap("localhost", listener.local_addr().unwrap().port(), false);
        let server = tokio::spawn(async move {
            // Answers the first round, and then only reads.
            let mut dead = accept(&listener).await;
            for response in [session(3), delta("s", "s", &[], &[], &[])] {
                receive(&mut dead).await.unwrap();
                answer(&mut dead, response, false).await;
            }
            assert_eq!(receive(&mut dead).await.unwrap().line, "POST /api");
            assert!(receive(&mut dead).await.is_none());
            // The next round, which keeps its session again.
            let mut kept = accept(&listener).await;
            receive(&mut kept).await.unwrap();
            answer(&mut kept, session(3), false).await;
            // The write does not use it.
            let mut conn = accept(&listener).await;
            for response in [
                session(3),
                reply("Email/set", json!({"newState":"t","updated":{"A":null}})),
            ] {
                receive(&mut conn).await.unwrap();
                answer(&mut conn, response, false).await;
            }
            assert!(receive(&mut kept).await.is_none());
        });
        jmap.folders().await.unwrap();
        jmap.page("a", since, 3).await.unwrap();
        jmap.folders().await.unwrap();
        let start = Instant::now();
        let page = jmap.page("a", since, 3).await;
        assert_eq!(page.err(), Some(Failure::Interrupted));
        assert!(start.elapsed() < 2 * CONNECT_LIMIT);
        jmap.disconnect();
        jmap.folders().await.unwrap();
        jmap.folders().await.unwrap();
        assert_eq!(jmap.write("a", &change).await, Written::Done);
        server.await.unwrap();
    });
}

#[test]
fn a_connection_that_dies_during_a_request_is_noticed_soon() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut jmap = jmap("localhost", listener.local_addr().unwrap().port(), false);
        let server = tokio::spawn(async move {
            // Before the answer, and in the middle of it.
            for begin in ["", "HTTP/1.1 200 OK\r\nContent-Length: 99\r\n\r\n{"] {
                let mut conn = accept(&listener).await;
                receive(&mut conn).await.unwrap();
                answer(&mut conn, session(3), false).await;
                assert_eq!(receive(&mut conn).await.unwrap().line, "POST /api");
                answer(&mut conn, json!(begin), false).await;
                assert!(receive(&mut conn).await.is_none());
            }
        });
        for _ in 0..2 {
            let page = jmap.page("a", Position::Since("s"), 3);
            let page = timeout(2 * ANSWER_LIMIT, page)
                .await
                .expect("still waiting");
            assert_eq!(page.err(), Some(Failure::Interrupted));
            jmap.disconnect();
        }
        server.await.unwrap();
    });
}

/// The mailboxes `inbox`, `l` and `bin`, and these.
fn boxes(more: &Value) -> Value {
    let mut list = json!([{"id":"inbox","name":"Inbox","role":"inbox","parentId":null},
        {"id":"l","name":"Label","role":null,"parentId":null},
        // Not at the top.
        {"id":"old","name":"Archive","role":null,"parentId":"l"},
        {"id":"bin","name":"Papierkorb","role":"trash","parentId":null}]);
    let all = list.as_array_mut().unwrap();
    all.extend(more.as_array().unwrap().iter().cloned());
    reply(
        "Mailbox/get",
        json!({"state":"m","notFound":[],"list":list}),
    )
}

#[test]
fn a_moved_message_leaves_the_inbox_and_a_missing_archive_is_made() {
    let moved = || reply("Email/set", json!({"newState":"t","updated":{"A":null}}));
    let archive = json!([{"id":"arch","name":"Archive","role":null,"parentId":null}]);
    let made = |answer: Value| reply("Mailbox/set", answer);
    let unsupported = Written::Refused(Refusal::Unsupported);
    let to_archive = |id: &str| json!({"mailboxIds/inbox":null,"mailboxIds/bin":null,(format!("mailboxIds/{id}")):true});
    // Where to, the answers after the first list, the outcome, and the patch that was sent.
    let cases = [
        (
            Goal::Trash,
            archive.clone(),
            vec![moved()],
            Written::Done,
            Some(json!({"mailboxIds":{"bin":true}})),
        ),
        (
            Goal::Inbox,
            json!([]),
            vec![moved()],
            Written::Done,
            Some(json!({"mailboxIds/bin":null,"mailboxIds/inbox":true})),
        ),
        (
            Goal::Inbox,
            archive.clone(),
            vec![moved()],
            Written::Done,
            Some(json!({"mailboxIds/arch":null,"mailboxIds/bin":null,"mailboxIds/inbox":true})),
        ),
        (
            Goal::Archive,
            archive.clone(),
            vec![moved()],
            Written::Done,
            Some(to_archive("arch")),
        ),
        // Made elsewhere since the names were read.
        (
            Goal::Archive,
            json!([]),
            vec![boxes(&archive), moved()],
            Written::Done,
            Some(to_archive("arch")),
        ),
        (
            Goal::Archive,
            json!([]),
            vec![
                boxes(&json!([])),
                made(json!({"newState":"n","created":{"new":{"id":"made"}}})),
                moved(),
            ],
            Written::Done,
            Some(to_archive("made")),
        ),
        (
            Goal::Archive,
            json!([]),
            vec![
                boxes(&json!([])),
                made(json!({"newState":"n","notCreated":{"new":{"type":"forbidden"}}})),
            ],
            unsupported,
            None,
        ),
        // The move was not sent, so it is tried again later.
        (
            Goal::Archive,
            json!([]),
            vec![
                boxes(&json!([])),
                json!("HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n{"),
            ],
            Written::NotSent(Failure::Interrupted),
            None,
        ),
    ];
    run(async {
        for (n, (to, more, answers, expected, patch)) in cases.into_iter().enumerate() {
            let mut responses = vec![session(3), boxes(&more)];
            responses.extend(answers);
            let (mut jmap, server) = peer(responses).await;
            assert_eq!(jmap.folders().await.unwrap(), ["a"]);
            jmap.mailboxes("a").await.unwrap();
            let id = "a/A".into();
            let written = jmap.relocate("a", &Move { id, to }).await;
            assert_eq!(written, expected, "{n}");
            let calls = server.await.unwrap();
            let last = calls.last().unwrap();
            match patch {
                Some(patch) => assert_eq!(last[1]["update"], json!({"A":patch}), "{n}"),
                None => assert_eq!(last[0], "Mailbox/set", "{n}"),
            }
            for call in calls.iter().filter(|call| call[0] == "Mailbox/set") {
                let new = json!({"new":{"name":"Archive","role":"archive"}});
                assert_eq!(call[1]["create"], new);
            }
        }
    });
}

#[test]
fn only_what_is_still_in_the_trash_and_nowhere_else_is_destroyed() {
    let at = |places: Value| get(json!([{"id":"A","mailboxIds":places}]));
    let bin = || at(json!({"bin":true}));
    let done = |answer: Value| reply("Email/set", answer);
    let changed = || reply("error", json!({"type":"stateMismatch"}));
    let mut gone = get(json!([]));
    gone["methodResponses"][0][1]["notFound"] = json!(["A"]);
    let lost = || json!("HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n{");
    let conflict = || Written::Refused(Refusal::Conflict);
    // The answers, the outcome, and how often a removal was sent.
    let cases = [
        (
            vec![bin(), done(json!({"newState":"n","destroyed":["A"]}))],
            Written::Done,
            1,
        ),
        // Somebody took it out of the trash, or it is somewhere else too.
        (vec![at(json!({"inbox":true}))], conflict(), 0),
        (vec![at(json!({"bin":true,"l":true}))], conflict(), 0),
        // Also between the two requests.
        (
            vec![bin(), changed(), at(json!({"inbox":true}))],
            conflict(),
            1,
        ),
        (
            vec![bin(), changed(), bin(), changed(), bin(), changed()],
            Written::NotSent(Failure::Interrupted),
            3,
        ),
        (vec![gone], Written::Done, 0),
        (vec![lost()], Written::NotSent(Failure::Interrupted), 0),
        (vec![bin(), lost()], Written::Unknown, 1),
        (
            vec![
                bin(),
                done(json!({"newState":"n","notDestroyed":{"A":{"type":"forbidden"}}})),
            ],
            Written::Refused(Refusal::Forbidden),
            1,
        ),
        (
            vec![bin(), done(json!({"newState":"n","destroyed":["B"]}))],
            Written::Unknown,
            1,
        ),
    ];
    run(async {
        for (n, (answers, expected, sent)) in cases.into_iter().enumerate() {
            let mut responses = vec![session(3), boxes(&json!([]))];
            responses.extend(answers);
            let (mut jmap, server) = peer(responses).await;
            jmap.folders().await.unwrap();
            jmap.mailboxes("a").await.unwrap();
            let (id, to) = ("a/A".into(), Goal::Nowhere);
            let written = jmap.relocate("a", &Move { id, to }).await;
            assert_eq!(written, expected, "{n}");
            let calls = server.await.unwrap();
            let removals = calls.iter().filter(|call| call[0] == "Email/set");
            let removals: Vec<_> = removals.map(|call| &call[1]).collect();
            assert_eq!(removals.len(), sent, "{n}");
            for args in removals {
                let only = json!({"accountId":"a","ifInState":"later","destroy":["A"]});
                assert_eq!(*args, only, "{n}");
            }
        }
    });
}

#[test]
fn a_mailbox_inside_others_has_their_names_in_front() {
    let more = json!([
        {"id":"deep","name":"2026","role":null,"parentId":"old"},
        {"id":"lost","name":"Lost","role":null,"parentId":"unknown"},
        {"id":"x","name":"X","role":null,"parentId":"y"},
        {"id":"y","name":"Y","role":null,"parentId":"x"},
    ]);
    run(async {
        let (mut jmap, server) = peer(vec![session(3), boxes(&more)]).await;
        jmap.folders().await.unwrap();
        let places = jmap.mailboxes("a").await.unwrap();
        let name = |id: &str| &*places.iter().find(|place| place.remote == id).unwrap().name;
        for (id, expected) in [
            ("l", "Label"),
            ("old", "Label/Archive"),
            ("deep", "Label/Archive/2026"),
            ("lost", "Lost"),
        ] {
            assert_eq!(name(id), expected);
        }
        // A circle ends somewhere.
        assert!(name("x").ends_with("X/Y/X"));
        server.await.unwrap();
    });
}

#[test]
fn a_lost_move_is_looked_up_by_its_mailboxes() {
    let archive = json!([{"id":"arch","name":"Old","role":"archive","parentId":null}]);
    let cases = [
        (Goal::Archive, json!({"arch":true,"l":true}), true),
        (Goal::Archive, json!({"inbox":true,"arch":true}), false),
        (Goal::Archive, json!({"arch":true,"bin":true}), false),
        (Goal::Inbox, json!({"inbox":true,"l":true}), true),
        (Goal::Inbox, json!({"bin":true,"l":true}), false),
        (Goal::Inbox, json!({"inbox":true,"arch":true}), false),
        (Goal::Nowhere, json!({"bin":true}), false),
        (Goal::Nowhere, json!({"l":true}), false),
        (Goal::Trash, json!({"bin":true}), true),
        (Goal::Trash, json!({"bin":true,"l":true}), false),
        (Goal::Trash, json!({"inbox":true}), false),
    ];
    run(async {
        let mut responses = vec![session(3), boxes(&archive)];
        for (_, mailboxes, _) in &cases {
            responses.push(get(
                json!([{"id":"A","keywords":{},"mailboxIds":mailboxes}]),
            ));
        }
        let mut gone = get(json!([]));
        gone["methodResponses"][0][1]["notFound"] = json!(["A"]);
        responses.push(gone);
        let (mut jmap, server) = peer(responses).await;
        jmap.folders().await.unwrap();
        jmap.mailboxes("a").await.unwrap();
        let wish = |to| Move {
            id: "a/A".into(),
            to,
        };
        for (to, mailboxes, moved) in cases {
            let found = jmap.relocated("a", &wish(to)).await;
            assert_eq!(found, Ok(moved), "{to:?} {mailboxes}");
        }
        assert_eq!(jmap.relocated("a", &wish(Goal::Trash)).await, Ok(true));
        server.await.unwrap();
    });
}
