//! In-memory probes of the published APIs. No credentials or provider traffic.
use aether_core::{Checkpoint, Scope};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};

async fn reply(peer: &mut BufReader<DuplexStream>, command: &str, response: &[u8]) {
    let mut line = String::new();
    peer.read_line(&mut line).await.unwrap();
    let (tag, body) = line.split_once(' ').unwrap();
    assert_eq!(body.trim_end(), command);
    peer.write_all(response).await.unwrap();
    peer.write_all(format!("{tag} OK completed\r\n").as_bytes())
        .await
        .unwrap();
}

#[tokio::test]
async fn async_imap_inventory_and_cancel_by_disconnect() {
    use tokio::time::{Duration, timeout};
    let (stream, server) = tokio::io::duplex(512);
    let mut peer = BufReader::new(server);
    let script = async {
        reply(&mut peer, "LOGIN \"test\" \"fixture\"", b"").await;
        reply(
            &mut peer,
            "SELECT \"INBOX\" (CONDSTORE)",
            b"* 2 EXISTS\r\n* OK [UIDVALIDITY 42] valid\r\n* OK [HIGHESTMODSEQ 9] state\r\n",
        )
        .await;
        reply(&mut peer, "UID SEARCH ALL", b"* SEARCH 3 7\r\n").await;
        let mut command = String::new();
        peer.read_line(&mut command).await.unwrap();
        assert!(command.ends_with(" UID SEARCH ALL\r\n"));
        peer.write_all(b"* SEARCH 7\r\n").await.unwrap();
        command.clear();
        assert_eq!(peer.read_line(&mut command).await.unwrap(), 0);
    };
    let client = async {
        let mut session = async_imap::Client::new(stream)
            .login("test", "fixture")
            .await
            .map_err(|(err, _)| err)
            .unwrap();
        let mailbox = session.select_condstore("INBOX").await.unwrap();
        assert_eq!(
            (mailbox.uid_validity, mailbox.highest_modseq),
            (Some(42), Some(9))
        );
        assert_eq!(session.uid_search("ALL").await.unwrap(), [3, 7].into());
        assert!(
            timeout(Duration::from_millis(50), session.uid_search("ALL"))
                .await
                .is_err()
        );
        drop(session);
    };
    timeout(Duration::from_secs(3), async {
        tokio::join!(script, client);
    })
    .await
    .unwrap();
}

#[test]
fn imap_next_fragmented_vanished_and_size_limit() {
    use imap_next::{
        Interrupt, Io, State,
        client::{Client, Error, Event, Options},
        imap_types::response::Data,
    };
    let mut options = Options::default();
    options.discard_greeting = true;
    options.max_response_size = 64;
    let mut client = Client::new(options);
    client.enqueue_input(b"* VANISHED (EAR");
    assert!(matches!(
        client.next(),
        Err(Interrupt::Io(Io::NeedMoreInput))
    ));
    client.enqueue_input(b"LIER) 3,7\r\n");
    let Event::DataReceived {
        data: Data::Vanished { earlier, .. },
    } = client.next().unwrap()
    else {
        panic!("expected VANISHED")
    };
    assert!(earlier);
    client.enqueue_input(format!("* OK {}\r\n", "x".repeat(80)).as_bytes());
    assert!(matches!(
        client.next(),
        Err(Interrupt::Error(Error::ResponseTooLong { .. }))
    ));
}

#[test]
fn pimalaya_watch_requires_qresync_and_valid_uids() {
    use io_email::imap::convert::{parse_mailbox, parse_uids};
    use io_imap::{
        types::response::Capability,
        watch::{ImapMailboxWatch, ImapMailboxWatchError},
    };
    assert!(parse_uids(&["3", "7"]).is_ok());
    assert!(parse_uids(&["0"]).is_err());
    let watch = |caps: &[Capability<'static>]| {
        ImapMailboxWatch::new(caps, parse_mailbox("INBOX").unwrap(), Default::default())
    };
    assert!(matches!(
        watch(&[]),
        Err(ImapMailboxWatchError::QresyncUnsupported)
    ));
    assert!(watch(&[Capability::QResync]).is_ok());
}

#[test]
fn jmap_changes_resume_and_reset() {
    use jmap_client::{
        core::{
            changes::ChangesResponse,
            error::{MethodError, MethodErrorType},
        },
        email::Email,
    };
    let initial = Checkpoint::new(Scope { account: 1, id: 7 });
    let mut current = initial.advance(&initial, Some("s1".into())).unwrap();
    let mut ids = std::collections::BTreeSet::from(["A".to_owned(), "B".to_owned()]);
    let mut more = true;
    for raw in [
        r#"{"accountId":"a","oldState":"s1","newState":"s2","hasMoreChanges":true,"created":["C"],"updated":[],"destroyed":["A"]}"#,
        r#"{"accountId":"a","oldState":"s2","newState":"s3","hasMoreChanges":false,"created":["D"],"updated":[],"destroyed":["C"]}"#,
    ] {
        assert!(more);
        let page: ChangesResponse<Email> = serde_json::from_str(raw).unwrap();
        assert_eq!(page.account_id(), "a");
        assert_eq!(current.cursor(), Some(page.old_state()));
        let request = current.clone();
        current = current
            .advance(&request, Some(page.new_state().into()))
            .unwrap();
        assert!(
            current
                .advance(&request, Some(page.new_state().into()))
                .is_err()
        );
        ids.extend(page.created().iter().cloned());
        for id in page.destroyed() {
            ids.remove(id);
        }
        more = page.has_more_changes();
    }
    assert!(!more);
    assert_eq!(ids, ["B".to_owned(), "D".to_owned()].into());
    let error: MethodError = serde_json::from_str(r#"{"type":"cannotCalculateChanges"}"#).unwrap();
    assert_eq!(error.error(), &MethodErrorType::CannotCalculateChanges);
    current = current.advance(&current, None).unwrap();
    assert_eq!(current.cursor(), None);
}

// Characterization of io-imap 0.1.0. If this changes, review the adapter decision.
#[test]
fn pimalaya_watcher_reuses_initial_epoch_after_uidvalidity_change() {
    use ImapCoroutineState::Yielded;
    use ImapMailboxWatchYield::{WantsRead, WantsWrite};
    use io_imap::{
        codec::fragmentizer::Fragmentizer,
        coroutine::{ImapCoroutine, ImapCoroutineState},
        types::response::Capability,
        watch::{ImapMailboxWatch, ImapMailboxWatchYield},
    };

    let mut watch = ImapMailboxWatch::new(
        &[Capability::QResync],
        "INBOX".try_into().unwrap(),
        Default::default(),
    )
    .unwrap();
    let mut decoder = Fragmentizer::new(4096);
    let mut input = None;
    let mut idle_tag = String::new();
    let mut resyncs = 0;
    for _ in 0..50 {
        let step = watch.resume(&mut decoder, input.take().as_deref());
        let command = match step {
            Yielded(WantsRead) => panic!("unexpected read"),
            Yielded(WantsWrite(bytes)) => String::from_utf8(bytes).unwrap(),
            _ => panic!("watch stopped or emitted an unexpected change"),
        };
        let (tag, body) = command.trim_end().split_once(' ').unwrap_or(("", "DONE"));
        let reply = if body.starts_with("ENABLE ") {
            format!("* ENABLED QRESYNC CONDSTORE\r\n{tag} OK enabled\r\n")
        } else if body.starts_with("SELECT ") {
            let epoch = if body.contains("QRESYNC") {
                resyncs += 1;
                if resyncs == 2 {
                    assert!(body.contains("QRESYNC (42 "), "{body}");
                    return;
                }
                43
            } else {
                42
            };
            format!(
                "* 1 EXISTS\r\n* OK [UIDVALIDITY {epoch}] valid\r\n* OK [HIGHESTMODSEQ 9] modseq\r\n{tag} OK selected\r\n"
            )
        } else if body.contains("FETCH ") {
            format!("* 1 FETCH (UID 7 FLAGS ())\r\n{tag} OK fetched\r\n")
        } else if body == "IDLE" {
            idle_tag = tag.to_owned();
            "+ idling\r\n* 2 EXISTS\r\n".into()
        } else {
            assert_eq!(command, "DONE\r\n");
            format!("{idle_tag} OK done\r\n")
        };
        assert!(
            matches!(watch.resume(&mut decoder, None), Yielded(WantsRead)),
            "after {body}"
        );
        input = Some(reply.into_bytes());
    }
    panic!("no second resync");
}

#[test]
fn imap_next_idle_exit_waits_for_server_ack() {
    use imap_next::{
        Interrupt, Io, State,
        client::{Client, Event, Options},
        imap_types::command::{Command, CommandBody},
    };
    let mut client = Client::new(Options::default());
    client.enqueue_input(b"* OK ready\r\n");
    assert!(matches!(client.next(), Ok(Event::GreetingReceived { .. })));
    let idle = client.enqueue_command(Command {
        tag: "A1".try_into().unwrap(),
        body: CommandBody::Idle,
    });
    assert!(
        matches!(client.next(),Err(Interrupt::Io(Io::Output(bytes))) if bytes == b"A1 IDLE\r\n")
    );
    assert!(matches!(client.next(), Ok(Event::IdleCommandSent { .. })));
    client.enqueue_input(b"+ idling\r\n");
    assert!(matches!(client.next(), Ok(Event::IdleAccepted { .. })));
    assert_eq!(client.set_idle_done(), Some(idle));
    assert!(matches!(client.next(),Err(Interrupt::Io(Io::Output(bytes))) if bytes == b"DONE\r\n"));
    assert!(matches!(client.next(), Ok(Event::IdleDoneSent { .. })));
    assert!(matches!(
        client.next(),
        Err(Interrupt::Io(Io::NeedMoreInput))
    ));
    client.enqueue_input(b"A1 OK idle ended\r\n");
    assert!(matches!(client.next(), Ok(Event::StatusReceived { .. })));
}

#[test]
fn pimalaya_checkpoint_round_trip_and_truncation() {
    use io_email::envelope::imap::diff::ImapState;
    let saved = ImapState {
        uid_validity: 42,
        highest_mod_seq: u64::from(u32::MAX) + 1,
        highest_uid: 7,
    };
    let bytes = saved.encode();
    assert!(ImapState::decode(&bytes[..15]).is_none());
    let restored = ImapState::decode(&bytes).unwrap();
    assert_eq!(restored.uid_validity, saved.uid_validity);
    assert_eq!(restored.highest_mod_seq, saved.highest_mod_seq);
    assert_eq!(restored.highest_uid, saved.highest_uid);
}

#[tokio::test]
async fn jmap_stalled_session_body_times_out() {
    use jmap_client::client::Client;
    use tokio::{
        io::AsyncReadExt,
        net::TcpListener,
        time::{Duration, timeout},
    };

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = async {
        let (socket, _) = listener.accept().await.unwrap();
        let mut peer = BufReader::new(socket);
        let mut line = String::new();
        peer.read_line(&mut line).await.unwrap();
        assert!(line.starts_with("GET /.well-known/jmap "));
        while line != "\r\n" {
            line.clear();
            assert_ne!(peer.read_line(&mut line).await.unwrap(), 0);
        }
        peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 32\r\n\r\n{")
            .await
            .unwrap();
        assert_eq!(peer.read(&mut [0; 1]).await.unwrap(), 0);
    };
    let request = Client::new()
        .credentials("synthetic")
        .timeout(Duration::from_secs(1))
        .connect(&url);
    let (_, result) = timeout(Duration::from_secs(5), async {
        tokio::join!(server, request)
    })
    .await
    .unwrap();
    assert!(matches!(result, Err(jmap_client::Error::Transport(e)) if e.is_timeout()));
}
