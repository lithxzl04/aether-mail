//! One session with every kind of stored account, through the same function as the daemon.
use super::{
    imap::{END, SELECT, hello, mail as message, selected, serve_text},
    run,
    wire::{BASIC, accept, answer, delta, get, mail, names, receive, reply, serve_as, session},
};
use crate::{
    session::{
        Closed, Session, connect,
        tests::{PASS, pass, profile},
    },
    tls::tests::{encrypt, trusting},
};
use aether_storage::{Account, Outgoing, RecipientState, Server, Servers, Store};
use serde_json::json;
use std::{
    io::Write,
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};
use tokio::time::timeout;
use zeroize::Zeroizing;

fn server(port: u16, user: &str) -> Server {
    Server {
        host: "localhost".into(),
        port,
        starttls: false,
        user: user.into(),
    }
}

/// An SMTP server whose certificate the system does not trust. Takes one connection.
fn untrusted_smtp() -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        assert!(encrypt(&socket).write_all(b"220 hello\r\n").is_err());
    });
    (port, server)
}

#[test]
fn one_session_holds_every_kind_of_account() {
    // Deriving keys is slow on a busy computer, and the servers below do not wait forever.
    let (_tmp, dir, _) = profile();
    let mut store = Store::unlock(&dir, PASS).unwrap();
    let mut script = hello(false);
    let list = "* LIST () \"/\" INBOX\r\nTAG OK done\r\n";
    let folder = || (SELECT, selected(42, 3, None, "* 1 EXISTS\r\n"));
    let one = message(2, "", "over imap") + "TAG OK done\r\n";
    let flags = "* 1 FETCH (UID 2 FLAGS ())\r\nTAG OK done\r\n";
    let text = "* 1 FETCH (UID 2 BODY[]<0> {17}\r\nA: b\r\n\r\na walrus)\r\nTAG OK done\r\n";
    script.extend([
        ("LIST \"\" *", list.into()),
        folder(),
        (
            "UID FETCH 1:2 (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)]<0.8192>)",
            one,
        ),
        folder(),
        ("UID FETCH 1:2 (UID FLAGS)", flags.into()),
        ("UID FETCH 2 (UID BODY.PEEK[]<0.262144>)", text.into()),
        (END, String::new()),
    ]);
    let (imap, imap_server) = serve_text(vec![script]);
    let (smtp, smtp_server) = untrusted_smtp();
    let (only_smtp, only_smtp_server) = untrusted_smtp();
    run(async {
        let mut start = get(json!([]));
        start["methodResponses"][0][1]["state"] = json!("s");
        let (token, token_server) = serve_as(
            "Bearer synthetic password",
            vec![
                session(3),
                names(),
                start,
                reply("Email/query", json!({"ids":["A"],"position":0})),
                get(json!([mail("A")])),
                delta("s", "s", &[], &[], &[]),
                get(json!([{"id":"A", "bodyValues":{"1":{"value":"a walrus"}},
                    "textBody":[{"partId":"1", "type":"text/plain"}]}])),
            ],
        )
        .await;
        // The first request is for the queued message. Its pause must hold the sync as well.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let shared = listener.local_addr().unwrap().port();
        let shared_server = tokio::spawn(async move {
            let mut conn = accept(&listener).await;
            assert_eq!(receive(&mut conn).await.unwrap().login, BASIC);
            let busy = "HTTP/1.1 503 Busy\r\nRetry-After: 120\r\nContent-Length: 0\r\n\r\n";
            answer(&mut conn, json!(busy), true).await;
            let again = timeout(Duration::from_secs(1), listener.accept()).await;
            assert!(again.is_err(), "a second connection during the pause");
        });

        let accounts = [
            Servers::Imap {
                imap: server(imap, "me"),
                smtp: server(smtp, "me too"),
            },
            Servers::Jmap(server(token, "unused")),
            Servers::Jmap(server(shared, "me")),
            Servers::Smtp(server(only_smtp, "me")),
        ];
        tokio::task::spawn_blocking(move || {
            for (n, servers) in (3..).zip(accounts) {
                let address = format!("{n}@example.test");
                let account = Account {
                    token: n == 4,
                    secret: Zeroizing::new("synthetic password".into()),
                    servers,
                    address: address.clone(),
                };
                assert_eq!(store.add_account(&account), Ok(n));
                if n != 4 {
                    let out = Outgoing {
                        id: [1; 16],
                        sender: &address,
                        recipients: &["to@example.test"],
                        message: b"Message-ID: <a@example.test>\r\n\r\nsynthetic\r\n",
                    };
                    store.queue(n, &out, 0).unwrap();
                }
            }
            drop(store);

            let session = Session::unlock(dir.clone(), pass(), |accounts, tasks| {
                connect(accounts, tasks, Some(trusting()))
            })
            .unwrap();
            // Nothing but the stored accounts, and SMTP accounts do not sync.
            let expected = "unlocked 3=synced@2 4=synced@1 5=paused \
                outbox=3:untrusted-certificate,6:untrusted-certificate";
            let until = Instant::now() + Duration::from_secs(20);
            loop {
                let status = session.status().get();
                if status == expected {
                    break;
                }
                assert!(Instant::now() < until, "{status}");
                thread::sleep(Duration::from_millis(20));
            }
            thread::sleep(Duration::from_millis(500));
            assert!(matches!(session.lock().unwrap(), Closed::Locked));

            let mut store = Store::unlock(&dir, PASS).unwrap();
            for (id, folder, word, found) in [
                (3, "INBOX", "imap", "42/0000000002"),
                (4, "a", "synthetic", "a/A"),
            ] {
                let scope = store.bind(id, folder).unwrap();
                assert_eq!(store.search(scope, word).unwrap(), [found]);
                assert_eq!(store.search(scope, "walrus").unwrap(), [found]);
            }
            for id in [3, 5, 6] {
                let recipient = store.outbox(id).unwrap().remove(0).recipients.remove(0);
                assert_eq!(recipient.state, RecipientState::Deferred);
                assert_eq!(recipient.attempts, 1);
            }
        })
        .await
        .unwrap();
        token_server.await.unwrap();
        shared_server.await.unwrap();
    });
    for server in [imap_server, smtp_server, only_smtp_server] {
        server.join().unwrap();
    }
}
