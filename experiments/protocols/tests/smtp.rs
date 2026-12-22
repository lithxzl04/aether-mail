// Synthetic loopback only. The three ledger slots correspond to a, b and c.
use lettre::transport::smtp::{
    client::AsyncSmtpConnection,
    commands::{Data, Mail, Rcpt},
    extension::ClientId,
};
use std::{fs, io::Write, net::SocketAddr, process, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    time::timeout,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Retry,
    Permanent,
    Unknown,
    Accepted,
}
use Outcome::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    DuringRecipients,
    BeforeData,
    LockBeforeContent,
    RetryOnly,
    LostReply,
    Lock,
    CrashAfterReply,
    Temporary,
    None,
}

async fn line(peer: &mut BufReader<TcpStream>, expected: &str) {
    let mut actual = String::new();
    peer.read_line(&mut actual).await.unwrap();
    assert_eq!(actual, expected);
}

async fn server(listener: TcpListener, fault: Fault) -> Option<BufReader<TcpStream>> {
    let (socket, _) = listener.accept().await.unwrap();
    let mut peer = BufReader::new(socket);
    peer.write_all(b"220 mock.test ready\r\n").await.unwrap();
    let mut script = vec![
        ("EHLO client.test", "250 mock.test"),
        ("MAIL FROM:<sender@example.test>", "250 sender"),
    ];
    if fault == Fault::RetryOnly {
        script.push(("RCPT TO:<b@example.test>", "450 busy"));
    } else {
        script.extend([
            ("RCPT TO:<a@example.test>", "250 recipient"),
            ("RCPT TO:<b@example.test>", "450 busy"),
            ("RCPT TO:<c@example.test>", "550 rejected"),
        ]);
    }
    for (command, reply) in script {
        line(&mut peer, &format!("{command}\r\n")).await;
        if fault == Fault::DuringRecipients && command == "RCPT TO:<b@example.test>" {
            return None;
        }
        peer.write_all(format!("{reply}\r\n").as_bytes())
            .await
            .unwrap();
    }
    if fault == Fault::RetryOnly {
        line(&mut peer, "").await;
        return None;
    }
    line(&mut peer, "DATA\r\n").await;
    if fault == Fault::LockBeforeContent {
        return Some(peer);
    }
    if fault == Fault::BeforeData {
        return None;
    }
    peer.write_all(b"354 continue\r\n").await.unwrap();
    for expected in ["Subject: synthetic", "", "..body", "."] {
        line(&mut peer, &format!("{expected}\r\n")).await;
    }
    match fault {
        Fault::LostReply => return None,
        Fault::Lock => return Some(peer),
        Fault::Temporary => peer.write_all(b"451 try later\r\n").await.unwrap(),
        _ => peer.write_all(b"250 queued\r\n").await.unwrap(),
    }
    None
}

async fn submit(addr: SocketAddr, ledger: &mut [Outcome; 3], fault: Fault) {
    let mut conn = AsyncSmtpConnection::connect_tokio1(
        addr,
        None,
        &ClientId::Domain("client.test".into()),
        None,
        None,
    )
    .await
    .unwrap();
    let sender = "sender@example.test".parse().unwrap();
    assert!(
        conn.command(Mail::new(Some(sender), vec![]))
            .await
            .unwrap()
            .has_code(250)
    );
    let mut accepted = Vec::new();
    for (slot, name) in ["a", "b", "c"].iter().enumerate() {
        if ledger[slot] != Retry {
            continue;
        }
        let recipient = format!("{name}@example.test").parse().unwrap();
        match conn.command(Rcpt::new(recipient, vec![])).await {
            Ok(reply) if reply.has_code(250) => accepted.push(slot),
            Err(err) if err.is_transient() => ledger[slot] = Retry,
            Err(err) if err.is_permanent() => ledger[slot] = Permanent,
            Err(err) if err.status().is_none() => {
                assert_eq!(fault, Fault::DuringRecipients);
                return;
            }
            other => panic!("unexpected synthetic RCPT result {other:?}"),
        }
    }
    if accepted.is_empty() {
        return;
    }
    match conn.command(Data).await {
        Ok(reply) => assert!(reply.has_code(354)),
        Err(err) => {
            assert_eq!(fault, Fault::BeforeData);
            assert!(err.status().is_none());
            return;
        }
    }
    for &slot in &accepted {
        ledger[slot] = Unknown;
    }
    if fault == Fault::CrashAfterReply {
        let mut file = fs::File::create_new("ledger").unwrap();
        writeln!(file, "{ledger:?}").unwrap();
        file.sync_all().unwrap();
    }
    let outcome = match conn.message(b"Subject: synthetic\r\n\r\n.body\r\n").await {
        Ok(reply) if reply.has_code(250) => {
            if fault == Fault::CrashAfterReply {
                process::exit(42);
            }
            Accepted
        }
        Err(err) if err.is_transient() => Retry,
        Err(err) if err.is_permanent() => Permanent,
        Err(err) if err.status().is_none() => return,
        other => panic!("unexpected synthetic DATA result {other:?}"),
    };
    for slot in accepted {
        ledger[slot] = outcome;
    }
}

async fn attempt(fault: Fault, ledger: &mut [Outcome; 3]) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    timeout(Duration::from_secs(5), async {
        let mut peer = tokio::spawn(server(listener, fault));
        if matches!(fault, Fault::Lock | Fault::LockBeforeContent) {
            let mut socket = tokio::select! {
                result = &mut peer => result.unwrap().unwrap(),
                _ = submit(addr, ledger, fault) => panic!("completed without a reply"),
            };
            // Dropping the pending submission models cancellation at vault lock.
            line(&mut socket, "").await;
        } else {
            submit(addr, ledger, fault).await;
            assert!(peer.await.unwrap().is_none());
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn recipient_outcomes_at_data_boundaries() {
    let mut interrupted = [Retry; 3];
    attempt(Fault::DuringRecipients, &mut interrupted).await;
    assert_eq!(interrupted, [Retry; 3]);
    for (fault, expected) in [
        (Fault::BeforeData, Retry),
        (Fault::LockBeforeContent, Retry),
        (Fault::LostReply, Unknown),
        (Fault::Lock, Unknown),
        (Fault::Temporary, Retry),
        (Fault::None, Accepted),
    ] {
        let mut ledger = [Retry; 3];
        attempt(fault, &mut ledger).await;
        assert_eq!(ledger, [expected, Retry, Permanent], "{fault:?}");
    }
}

#[tokio::test]
async fn bounded_retries_exclude_unknown_accepted_and_permanent() {
    for fault in [Fault::LostReply, Fault::None] {
        let mut ledger = [Retry; 3];
        attempt(fault, &mut ledger).await;
        let original = ledger;
        let start = tokio::time::Instant::now();
        // Compressed trial delays. Each new peer checks the entire envelope.
        for delay in [10, 20, 40] {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            attempt(Fault::RetryOnly, &mut ledger).await;
            assert_eq!(ledger, original);
        }
        assert!(start.elapsed() >= Duration::from_millis(70));
    }
}

#[tokio::test]
async fn crash_before_receipt_commit() {
    if std::env::var_os("AETHER_SMTP_CRASH_CHILD").is_some() {
        attempt(Fault::CrashAfterReply, &mut [Retry; 3]).await;
        panic!("missing final acceptance");
    }
    let dir = std::env::temp_dir().join(format!("aether-smtp-{}", process::id()));
    fs::create_dir(&dir).unwrap();
    let status = process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_before_receipt_commit"])
        .current_dir(&dir)
        .env("AETHER_SMTP_CRASH_CHILD", "1")
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(42));
    let saved = fs::read_to_string(dir.join("ledger")).unwrap();
    fs::remove_file(dir.join("ledger")).unwrap();
    fs::remove_dir(dir).unwrap();
    assert_eq!(saved, "[Unknown, Retry, Permanent]\n");
}
