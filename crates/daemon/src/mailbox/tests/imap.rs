//! The IMAP adapter against scripted TLS connections on loopback, and against a server that
//! speaks real IMAP text while others change its mailbox.
use super::{Bench, PAGE, Random, Server, converge, pull, run};
use crate::{
    mailbox::{
        ANSWER_LIMIT, Batch, Body, Coverage, Db, Failure, File, Goal, Item, Mailbox, Move,
        Mutation, PIECE, Piece, Place, Position, Refusal, Stop, TEXT_BYTES, Wishes, Written,
        imap::Imap, push,
    },
    outbox::since_1970,
    tls::{
        CONNECT_LIMIT,
        tests::{Stream, encrypt, trusting},
    },
};
use aether_core::Scope;
use aether_storage::{Change, Envelope, Marks, Operation, OperationState, Page, Store};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

/// Commands without their tag, and the answers. `TAG` stands for the tag. A line that has none
/// belongs to the command before it. After `END` the client must not send anything.
pub(super) type Script = Vec<(&'static str, String)>;

pub(super) const END: &str = "END";
/// An empty line from the client. An empty command means that it sends nothing.
const BLANK: &str = "BLANK";
/// The server sends nothing for a while. Two of these are longer than the limit.
const PAUSE: &str = "PAUSE";
/// The user `me` with the password `synthetic password`.
const LOGIN: &str = "AUTHENTICATE PLAIN AG1lAHN5bnRoZXRpYyBwYXNzd29yZA==";

/// The test certificate is for localhost only.
fn imap(host: &str, port: u16) -> Imap {
    let server = aether_storage::Server {
        host: host.into(),
        port,
        starttls: false,
        user: "me".into(),
    };
    let password = Zeroizing::new("synthetic password".into());
    Imap::new(trusting(), server, password)
}

/// One script per connection. A connection closes after its last answer.
pub(super) fn peer(scripts: Vec<Script>) -> (Imap, JoinHandle<()>) {
    let (port, server) = serve_text(scripts);
    (imap("localhost", port), server)
}

pub(super) fn serve_text(scripts: Vec<Script>) -> (u16, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        for script in scripts {
            let (socket, _) = listener.accept().unwrap();
            let limit = Some(Duration::from_secs(10));
            socket.set_read_timeout(limit).unwrap();
            let mut stream = BufReader::new(encrypt(&socket));
            let mut tag = String::new();
            for (expected, answer) in script {
                if expected == PAUSE {
                    thread::sleep(ANSWER_LIMIT * 2 / 3);
                } else if expected == END {
                    let mut rest = Vec::new();
                    // Dropping the client ends the connection without a TLS goodbye.
                    let _ = stream.read_to_end(&mut rest);
                    assert_eq!(String::from_utf8_lossy(&rest), "");
                } else if !expected.is_empty() {
                    let mut line = String::new();
                    stream.read_line(&mut line).unwrap();
                    let line = if expected == BLANK && line == "\r\n" {
                        BLANK
                    } else {
                        line.trim_end()
                    };
                    let (sent, command) = line.split_once(' ').unwrap_or((&tag, line));
                    assert_eq!(command, expected);
                    tag = sent.to_owned();
                }
                let answer = answer.replace("TAG", &tag);
                stream.get_mut().write_all(answer.as_bytes()).unwrap();
            }
        }
    });
    (port, server)
}

/// The start of a connection, with or without QRESYNC. It is only listed after the login.
pub(super) fn hello(qresync: bool) -> Script {
    let offer = "* CAPABILITY IMAP4rev1 AUTH=PLAIN SASL-IR\r\nTAG OK done\r\n";
    let mut script = vec![
        ("", "* OK ready\r\n".to_owned()),
        ("CAPABILITY", offer.into()),
        (LOGIN, "TAG OK logged in\r\n".into()),
    ];
    if qresync {
        let offer = "* CAPABILITY IMAP4rev1 ENABLE CONDSTORE QRESYNC\r\nTAG OK done\r\n";
        script.push(("CAPABILITY", offer.into()));
        script.push((
            "ENABLE QRESYNC",
            "* ENABLED QRESYNC\r\nTAG OK done\r\n".into(),
        ));
    } else {
        let offer = "* CAPABILITY IMAP4rev1\r\nTAG OK done\r\n";
        script.push(("CAPABILITY", offer.into()));
    }
    script
}

/// The start of a connection to a server with CONDSTORE. Like iCloud, it lists QRESYNC and does
/// not confirm it.
fn hello_unconfirmed() -> Script {
    let mut script = hello(true);
    script.pop();
    script.push(("ENABLE QRESYNC", "TAG OK done\r\n".into()));
    script
}

pub(super) fn selected(epoch: u32, next: u32, modseq: Option<u32>, report: &str) -> String {
    let modseq = modseq.map_or("NOMODSEQ".into(), |n| format!("HIGHESTMODSEQ {n}"));
    format!(
        "* 3 EXISTS\r\n* OK [UIDVALIDITY {epoch}] a\r\n* OK [UIDNEXT {next}] b\r\n\
        * OK [{modseq}] c\r\n{report}TAG OK [READ-WRITE] done\r\n"
    )
}

pub(super) fn mail(uid: u32, flags: &str, subject: &str) -> String {
    let header = header(&format!("Subject: {subject}\r\n\r\n"));
    format!("* 1 FETCH (UID {uid} FLAGS ({flags}) {header})\r\n")
}

/// A header as a server sends it, with its length.
fn header(text: &str) -> String {
    let length = text.len();
    format!("BODY[HEADER.FIELDS (SUBJECT)]<0> {{{length}}}\r\n{text}")
}

/// An ID without the zeros that make it sort like its UID.
fn short(id: &str) -> String {
    let (epoch, uid) = id.split_once('/').unwrap();
    assert_eq!(uid.len(), 10);
    format!("{epoch}/{}", uid.trim_start_matches('0'))
}

/// The coverage and the changes as text.
fn shown(page: Result<Batch, Failure>) -> Result<(String, Vec<String>), Failure> {
    let Batch { coverage, changes } = page?;
    let coverage = match coverage {
        Coverage::Part(token) => format!("part {token}"),
        Coverage::Full(cursor) => format!("full {cursor}"),
        Coverage::Delta { cursor, more } => format!("delta {cursor} {more}"),
        Coverage::Compare { cursor, after } => format!("compare {cursor} after {after}"),
    };
    let change = |(id, item): (String, _)| match (short(&id), item) {
        (id, Item::Put(text, _, marks)) => format!("{id} put {text} {:?}", marks.flags),
        (id, Item::Mark(marks)) => format!("{id} mark {:?}", marks.flags),
        (id, Item::Gone) => format!("{id} gone"),
    };
    Ok((coverage, changes.into_iter().map(change).collect()))
}

pub(super) const LIST: &str = "LIST \"\" *";
pub(super) const SELECT: &str = "SELECT INBOX";
const SINCE_9: &str = "SELECT INBOX (QRESYNC (42 9))";
/// The list of a folder whose next UID is 100.
const ALL: &str =
    "UID FETCH 1:99 (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)]<0.8192>)";

#[test]
fn a_scan_resumes_after_its_last_uid_and_keeps_its_first_modseq() {
    let mut first = hello(true);
    first.push((SELECT, selected(42, 100, Some(9), "")));
    let page = [
        mail(3, "\\Seen \\Recent $Work", "hello\r\n  again"),
        // A change made meanwhile. It has no subject, and the first delta reports it.
        "* 1 FETCH (UID 3 FLAGS () MODSEQ (10))\r\n".into(),
        mail(70, "$seen", ""),
        mail(80, "", "cut off"),
    ];
    first.push((
        "UID FETCH 1:99 (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)]<0.8192>)",
        page.concat(),
    ));
    let mut second = hello(true);
    second.push((SELECT, selected(42, 101, Some(12), "")));
    second.push((
        "UID FETCH 71:100 (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)]<0.8192>)",
        mail(100, "", "new") + "TAG OK done\r\n",
    ));
    let (mut imap, server) = peer(vec![first, second]);
    run(async {
        let page = shown(imap.page("INBOX", Position::Start, 2).await).unwrap();
        assert_eq!(page.0, "part 42 9 71 0 0");
        // A keyword that looks like a system flag is not taken for one.
        let first = r#"42/3 put hello again {"$seen", "$work"}"#;
        assert_eq!(page.1, [first, "42/70 put  {}"]);
        // The third message was read but not returned, and then the connection ended.
        let from = Position::Resume("42 9 71 0 0");
        assert!(imap.page("INBOX", from, 2).await.is_err());
        imap.disconnect();
        let page = shown(imap.page("INBOX", from, 2).await).unwrap();
        assert_eq!(page.0, "full 42 9 101 0 0");
        assert_eq!(page.1, ["42/100 put new {}"]);
    });
    server.join().unwrap();
}

#[test]
fn a_split_report_keeps_the_old_cursor_until_its_last_page() {
    let report = "* VANISHED (EARLIER) 3,5:6\r\n* 1 FETCH (UID 7 FLAGS (\\Seen) MODSEQ (12))\r\n\
        * 2 FETCH (UID 20 FLAGS () MODSEQ (11))\r\n";
    // D9: the new modseq was announced, but the report ended early.
    let mut lost = hello(true);
    let cut = selected(42, 21, Some(12), report).replace("TAG OK [READ-WRITE] done\r\n", "");
    lost.push((SINCE_9, cut));
    let mut whole = hello(true);
    whole.push((SINCE_9, selected(42, 21, Some(12), report)));
    whole.push((
        "UID FETCH 10:20 (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)]<0.8192>)",
        mail(20, "", "new") + "TAG OK done\r\n",
    ));
    whole.push((
        "SELECT INBOX (QRESYNC (42 12))",
        selected(42, 21, Some(12), ""),
    ));
    let (mut imap, server) = peer(vec![lost, whole]);
    run(async {
        let old = "42 9 10 0 0";
        let from = Position::Since(old);
        let page = shown(imap.page("INBOX", from, PAGE).await);
        assert_eq!(page, Err(Failure::Interrupted));
        imap.disconnect();
        let page = shown(imap.page("INBOX", from, PAGE).await).unwrap();
        assert_eq!(page.0, format!("delta {old} true"));
        assert_eq!(page.1, ["42/3 gone", "42/5 gone", "42/6 gone"]);
        let page = shown(imap.page("INBOX", from, PAGE).await).unwrap();
        assert_eq!(page.0, "delta 42 12 10 0 0 true");
        assert_eq!(page.1, [r#"42/7 mark {"$seen"}"#]);
        let from = Position::Since("42 12 10 0 0");
        let page = shown(imap.page("INBOX", from, PAGE).await).unwrap();
        assert_eq!(page.0, "delta 42 12 21 0 0 false");
        assert_eq!(page.1, ["42/20 put new {}"]);
        // Nothing new: the same cursor and no changes.
        let from = Position::Since("42 12 21 0 0");
        let page = shown(imap.page("INBOX", from, PAGE).await).unwrap();
        assert_eq!(page, ("delta 42 12 21 0 0 false".into(), vec![]));
    });
    server.join().unwrap();
}

#[test]
fn void_positions_expire_and_broken_answers_do_not_commit() {
    use Failure::{AccessLost, Expired, Interrupted, Protocol};
    let huge = format!("* OK {}\r\n", "x".repeat(1 << 20));
    let cases = [
        // Another epoch, a server without QRESYNC, and one that went back in time.
        (SINCE_9, selected(43, 30, Some(12), ""), Expired),
        (SINCE_9, selected(42, 30, None, ""), Expired),
        (SINCE_9, selected(42, 30, Some(8), ""), Expired),
        (SINCE_9, selected(42, 9, Some(12), ""), Expired),
        // Every unused UID, as from a server that lost its history.
        (
            SINCE_9,
            selected(42, 30, Some(12), "* VANISHED (EARLIER) 1:4000000000\r\n"),
            Expired,
        ),
        (
            SINCE_9,
            selected(42, 30, Some(12), "* 1 FETCH (FLAGS ())\r\n"),
            Protocol,
        ),
        (SINCE_9, "* 3 EXISTS\r\nTAG OK done\r\n".into(), Protocol),
        (SINCE_9, "TAG BAD what\r\n".into(), Protocol),
        (SINCE_9, "OTHER OK done\r\n".into(), Protocol),
        (SINCE_9, "* nonsense\r\n".into(), Protocol),
        (SINCE_9, huge, Protocol),
        (SINCE_9, "* BYE later\r\n".into(), Interrupted),
        (
            SINCE_9,
            "TAG NO [UNAVAILABLE] later\r\n".into(),
            Interrupted,
        ),
        (SINCE_9, "TAG NO [NONEXISTENT] gone\r\n".into(), AccessLost),
        (SINCE_9, "TAG NO gone\r\n".into(), AccessLost),
    ];
    for (command, answer, failure) in cases {
        let case = answer[..answer.len().min(90)].to_owned();
        let mut script = hello(true);
        script.push((command, answer));
        let (mut imap, server) = peer(vec![script]);
        let page = run(imap.page("INBOX", Position::Since("42 9 10 0 0"), PAGE));
        assert_eq!(shown(page), Err(failure), "{case}");
        drop(imap);
        // The oversized answer may meet a closed socket.
        assert!(server.join().is_ok() || case.contains("xxx"), "{case}");
    }
    // A counted position may miss deletions that QRESYNC does not report again.
    let mut script = hello(true);
    script.push((SINCE_9, selected(42, 30, Some(12), "")));
    let (mut imap, server) = peer(vec![script]);
    let page = run(imap.page("INBOX", Position::Since("42 9 10 3 77"), PAGE));
    assert_eq!(shown(page), Err(Expired));
    drop(imap);
    server.join().unwrap();

    let (mut imap, _server) = peer(vec![]);
    for token in [
        "",
        // From before comparisons, when IDs did not sort.
        "1 1 1 0",
        "0 1 1 0 0",
        "1 1 0 0 0",
        "1 1 1 0 0 0",
        "a 1 1 0 0",
    ] {
        let page = run(imap.page("INBOX", Position::Since(token), PAGE));
        assert_eq!(shown(page), Err(Expired), "{token}");
    }
}

const TEXTS: &str =
    "UID FETCH 1:9 (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)]<0.8192>)";
const FLAGS: &str = "UID FETCH 1:9 (UID FLAGS)";

/// A folder without modseq, in epoch 42.
fn folder(next: u32, exists: u32) -> (&'static str, String) {
    let exists = format!("* {exists} EXISTS\r\n");
    (SELECT, selected(42, next, None, &exists))
}

fn listed(uids: &[(u32, &str)]) -> String {
    let line = |(uid, flags): &(u32, &str)| format!("* 1 FETCH (UID {uid} FLAGS ({flags}))\r\n");
    uids.iter().map(line).collect()
}

fn list(uids: &[(u32, &str)]) -> String {
    listed(uids) + "TAG OK done\r\n"
}

/// The stored messages, each with its flags.
async fn stored(db: &Db, scope: Scope) -> Vec<String> {
    let all = db.ask(move |store| store.stored(scope, "", 100)).await;
    let line = |(id, marks): (String, Marks)| {
        let flags = Vec::from_iter(marks.flags).join(" ");
        format!("{} {flags}", short(&id)).trim_end().to_owned()
    };
    all.unwrap().into_iter().map(line).collect()
}

/// The messages with a placeholder.
async fn unread(db: &Db, scope: Scope) -> Vec<String> {
    let found = db.ask(move |store| store.search(scope, "Aether")).await;
    let mut found: Vec<_> = found.unwrap().iter().map(|id| short(id)).collect();
    found.sort();
    found
}

/// Stores messages without flags under a cursor whose last comparison was long ago.
async fn store(db: &Db, uids: &'static [u32]) -> Scope {
    store_at(db, uids, format!("42 0 10 {} 1", uids.len())).await
}

async fn store_at(db: &Db, uids: &'static [u32], cursor: String) -> Scope {
    let account = db.account;
    db.ask(move |store| {
        let scope = store.bind(account, "INBOX")?;
        let base = store.checkpoint(scope)?;
        let ids: Vec<_> = uids.iter().map(|uid| format!("42/{uid:010}")).collect();
        let (blank, marks) = (Envelope::default(), Marks::default());
        let put = |id| Change::Put {
            id,
            body: "text",
            envelope: &blank,
            marks: &marks,
        };
        let changes: Vec<_> = ids.iter().map(|id| put(id)).collect();
        store.apply(&base, Page::Complete(cursor), &changes)?;
        Ok(scope)
    })
    .await
    .unwrap()
}

#[test]
fn without_qresync_a_folder_is_compared_only_when_it_may_have_changed() {
    let mut script = hello(false);
    script.extend([
        folder(10, 3),
        (
            TEXTS,
            mail(4, "\\Seen", "a") + &mail(7, "", "b") + &mail(8, "", "c") + "TAG OK done\r\n",
        ),
        // What changed during the scan only shows in a comparison.
        folder(10, 3),
        (FLAGS, list(&[(4, ""), (7, ""), (8, "")])),
        // Nothing changed, so nothing is listed.
        folder(10, 3),
        // A message is gone.
        folder(10, 2),
        (FLAGS, list(&[(4, ""), (8, "\\Answered")])),
        // One is new, and the number fits.
        folder(12, 3),
        (
            "UID FETCH 10:11 (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)]<0.8192>)",
            mail(11, "", "d") + "TAG OK done\r\n",
        ),
        // Aether changes a flag itself.
        (
            "UID STORE 8 +FLAGS (\\Flagged)",
            "* 2 FETCH (UID 8 FLAGS (\\Answered \\Flagged))\r\nTAG OK done\r\n".into(),
        ),
        // The confirmed change is stored already, so nothing is listed for it.
        folder(12, 3),
        folder(12, 3),
        (END, String::new()),
    ]);
    let (mut imap, server) = peer(vec![script]);
    let bench = Bench::new();
    let db = bench.db(1);
    run(async {
        let scope = db.ask(|store| store.bind(1, "INBOX")).await.unwrap();
        let at = || db.ask(move |store| store.checkpoint(scope));
        pull(&db, &mut imap, "INBOX", scope).await.unwrap();
        assert_eq!(stored(&db, scope).await, ["42/4", "42/7", "42/8"]);

        let base = at().await.unwrap();
        pull(&db, &mut imap, "INBOX", scope).await.unwrap();
        assert!(at().await.unwrap() == base);

        let waiting = Operation {
            id: [1; 16],
            payload: b"+$flagged 42/0000000008".to_vec(),
        };
        db.ask(move |store| store.enqueue(&base, &waiting))
            .await
            .unwrap();
        pull(&db, &mut imap, "INBOX", scope).await.unwrap();
        assert_eq!(stored(&db, scope).await, ["42/4", "42/8 $answered"]);
        // A new scan would have held it.
        let head = db.ask(move |store| store.outstanding(scope)).await.unwrap();
        assert!(matches!(head, Some((_, OperationState::Pending))));

        pull(&db, &mut imap, "INBOX", scope).await.unwrap();
        assert_eq!(
            stored(&db, scope).await,
            ["42/4", "42/8 $answered", "42/11"]
        );
        push(&db, &mut imap, "INBOX", scope, false).await.unwrap();
        let flagged = ["42/4", "42/8 $answered $flagged", "42/11"];
        assert_eq!(stored(&db, scope).await, flagged);
        pull(&db, &mut imap, "INBOX", scope).await.unwrap();
        assert_eq!(stored(&db, scope).await, flagged);
        pull(&db, &mut imap, "INBOX", scope).await.unwrap();
    });
    drop(imap);
    server.join().unwrap();
}

const CONDSTORE: &str = "SELECT INBOX (CONDSTORE)";

/// A folder with modseq, in epoch 42.
fn counted(next: u32, modseq: u32, exists: u32) -> (&'static str, String) {
    let exists = format!("* {exists} EXISTS\r\n");
    (CONDSTORE, selected(42, next, Some(modseq), &exists))
}

#[test]
fn with_condstore_only_changed_flags_are_asked_for() {
    let mut script = hello_unconfirmed();
    script.extend([
        counted(10, 9, 3),
        (
            TEXTS,
            mail(4, "\\Seen", "a") + &mail(7, "", "b") + &mail(8, "", "c") + "TAG OK done\r\n",
        ),
        // The modseq and the number are those of the scan's start, so there is nothing to list.
        counted(10, 9, 3),
        // Two flags changed, and another one while the server answers.
        counted(10, 12, 3),
        (
            "UID FETCH 1:9 (UID FLAGS) (CHANGEDSINCE 9)",
            listed(&[(4, ""), (7, "\\Seen")])
                + "* 3 FETCH (FLAGS (\\Draft) MODSEQ (13))\r\nTAG OK done\r\n",
        ),
        // Aether changes one itself.
        (
            "UID STORE 8 +FLAGS (\\Flagged)",
            "* 3 FETCH (UID 8 FLAGS (\\Draft \\Flagged) MODSEQ (14))\r\nTAG OK done\r\n".into(),
        ),
        counted(10, 14, 3),
        (
            "UID FETCH 1:9 (UID FLAGS) (CHANGEDSINCE 12)",
            // And one that came after the folder was opened.
            list(&[(8, "\\Draft \\Flagged"), (12, "")]),
        ),
        // A deletion does not have to raise the modseq.
        counted(10, 14, 2),
        (FLAGS, list(&[(4, ""), (8, "\\Draft \\Flagged")])),
        // The message with the highest modseq is gone.
        counted(10, 11, 1),
        (FLAGS, list(&[(4, "")])),
        counted(10, 11, 1),
        (END, String::new()),
    ]);
    let (mut imap, server) = peer(vec![script]);
    let bench = Bench::new();
    let db = bench.db(1);
    run(async {
        let scope = db.ask(|store| store.bind(1, "INBOX")).await.unwrap();
        pull(&db, &mut imap, "INBOX", scope).await.unwrap();
        assert_eq!(stored(&db, scope).await, ["42/4 $seen", "42/7", "42/8"]);
        pull(&db, &mut imap, "INBOX", scope).await.unwrap();
        assert_eq!(stored(&db, scope).await, ["42/4", "42/7 $seen", "42/8"]);

        let own = Operation {
            id: [1; 16],
            payload: b"+$flagged 42/0000000008".to_vec(),
        };
        let queue = move |store: &mut Store| store.enqueue(&store.checkpoint(scope)?, &own);
        db.ask(queue).await.unwrap();
        push(&db, &mut imap, "INBOX", scope, false).await.unwrap();
        for expected in [
            &["42/4", "42/7 $seen", "42/8 $draft $flagged"][..],
            &["42/4", "42/8 $draft $flagged"],
            &["42/4"],
            &["42/4"],
        ] {
            pull(&db, &mut imap, "INBOX", scope).await.unwrap();
            assert_eq!(stored(&db, scope).await, expected);
        }
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn a_split_flag_report_and_a_deletion_finish_in_one_poll() {
    let mut script = hello_unconfirmed();
    let changed = [(1, "\\Seen"), (2, "\\Seen"), (3, "\\Seen"), (4, "\\Seen")];
    script.extend([
        counted(10, 14, 4),
        ("UID FETCH 1:9 (UID FLAGS) (CHANGEDSINCE 9)", list(&changed)),
        (FLAGS, list(&changed)),
        (END, String::new()),
    ]);
    let (mut imap, server) = peer(vec![script]);
    let bench = Bench::new();
    let db = bench.db(1);
    run(async {
        let cursor = format!("42 9 10 5 {}", since_1970().as_secs());
        let scope = store_at(&db, &[1, 2, 3, 4, 5], cursor).await;
        pull(&db, &mut imap, "INBOX", scope).await.unwrap();
        assert_eq!(
            stored(&db, scope).await,
            ["42/1 $seen", "42/2 $seen", "42/3 $seen", "42/4 $seen"]
        );
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn with_condstore_a_folder_is_still_compared_once_a_day() {
    let now = since_1970().as_secs();
    let bench = Bench::new();
    for (account, compared, due) in [
        (1, now - 3600, false),
        (2, now - 2 * 24 * 3600, true),
        // The clock was set back.
        (3, now + 24 * 3600, true),
    ] {
        let mut script = hello_unconfirmed();
        script.push(counted(10, 9, 2));
        if due {
            script.push((FLAGS, list(&[(4, "\\Seen"), (8, "")])));
        }
        script.push((END, String::new()));
        let (mut imap, server) = peer(vec![script]);
        let db = bench.db(account);
        run(async {
            let scope = store_at(&db, &[4, 8], format!("42 9 10 2 {compared}")).await;
            pull(&db, &mut imap, "INBOX", scope).await.unwrap();
            let first = if due { "42/4 $seen" } else { "42/4" };
            assert_eq!(stored(&db, scope).await, [first, "42/8"]);
        });
        drop(imap);
        server.join().unwrap();
    }
}

#[test]
fn a_lost_comparison_that_stands_in_for_changed_flags_is_repeated() {
    let since = "UID FETCH 1:199 (UID FLAGS) (CHANGEDSINCE 9)";
    let many: Vec<_> = (1..=101).map(|uid| (uid, "\\Seen")).collect();
    let bench = Bench::new();
    // The modseq is lower than before, or there are too many changes to hold.
    for (account, before) in [(1, 20), (2, 9)] {
        let open = || {
            let mut script = hello_unconfirmed();
            script.push(counted(200, 12, 6));
            if before == 9 {
                script.push((since, list(&many)));
            }
            script
        };
        let flags = "UID FETCH 1:199 (UID FLAGS)";
        let all: Vec<_> = (1..=6).map(|uid| (uid, "\\Seen")).collect();
        let mut lost = open();
        lost.push((flags, listed(&all[..5])));
        let mut again = open();
        again.extend([
            (flags, list(&all)),
            counted(200, 12, 6),
            (END, String::new()),
        ]);
        let (mut imap, server) = peer(vec![lost, again]);
        let db = bench.db(account);
        run(async {
            let cursor = format!("42 {before} 200 6 {}", since_1970().as_secs());
            let scope = store_at(&db, &[1, 2, 3, 4, 5, 6], cursor).await;
            let result = pull(&db, &mut imap, "INBOX", scope).await;
            assert_eq!(result, Err(Stop::Server(Failure::Interrupted)));
            assert_eq!(stored(&db, scope).await[3..], ["42/4", "42/5", "42/6"]);
            imap.disconnect();
            for _ in 0..2 {
                pull(&db, &mut imap, "INBOX", scope).await.unwrap();
                let now = stored(&db, scope).await;
                assert!(now.iter().all(|m| m.ends_with(" $seen")), "{now:?}");
            }
        });
        drop(imap);
        server.join().unwrap();
    }
}

#[test]
fn a_list_that_ends_early_deletes_nothing() {
    use Failure::{Interrupted, Protocol};
    let bench = Bench::new();
    let some = listed(&[(4, "\\Seen"), (8, "")]);
    for (account, answer, expected) in [
        (1, some.clone(), Err(Interrupted)),
        (2, some.clone() + "TAG NO later\r\n", Err(Interrupted)),
        (3, some.clone() + "TAG BAD what\r\n", Err(Protocol)),
        // It says that there are three messages.
        (4, some.clone() + "TAG OK done\r\n", Err(Protocol)),
        (5, "TAG OK done\r\n".into(), Err(Protocol)),
        (6, some.clone() + "* 2 EXPUNGE\r\nTAG OK done\r\n", Ok(())),
        (7, some.clone() + "* VANISHED 7\r\nTAG OK done\r\n", Ok(())),
        // Removing a newer message cannot explain a gap in the original list.
        (
            8,
            some.clone() + "* VANISHED 11:10\r\nTAG OK done\r\n",
            Err(Protocol),
        ),
        (9, some + "* 4 EXPUNGE\r\nTAG OK done\r\n", Err(Protocol)),
    ] {
        let mut script = hello(false);
        script.extend([folder(10, 3), (FLAGS, answer)]);
        let (mut imap, server) = peer(vec![script]);
        let db = bench.db(account);
        run(async {
            let scope = store(&db, &[4, 7, 8]).await;
            let result = pull(&db, &mut imap, "INBOX", scope).await;
            assert_eq!(
                result,
                expected.map(|()| false).map_err(Stop::Server),
                "{account}"
            );
            let left = stored(&db, scope).await;
            let ids: Vec<_> = left.iter().map(|m| m.split(' ').next().unwrap()).collect();
            match expected {
                Ok(()) => assert_eq!(left, ["42/4 $seen", "42/8"]),
                Err(_) => assert_eq!(ids, ["42/4", "42/7", "42/8"], "{account}"),
            }
        });
        drop(imap);
        server.join().unwrap();
    }
}

#[test]
fn too_many_differences_expire_the_cursor() {
    let many: Vec<_> = (1..=101).map(|uid| (uid, "")).collect();
    let mut script = hello(false);
    script.extend([
        folder(200, 101),
        ("UID FETCH 1:199 (UID FLAGS)", list(&many)),
    ]);
    let (mut imap, server) = peer(vec![script]);
    run(async {
        let cursor = "42 0 200 101 1";
        imap.page("INBOX", Position::Since(cursor), PAGE)
            .await
            .unwrap();
        let stored = &[];
        let page = imap.page("INBOX", Position::Compare { cursor, stored }, PAGE);
        assert_eq!(shown(page.await), Err(Failure::Expired));
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn a_rejected_answer_keeps_what_can_be_read() {
    let text = |subject: &str| header(&format!("Subject: {subject}\r\n\r\n"));
    let line = |items: String| format!("* 1 FETCH ({items})\r\n");
    let answer = [
        // As Zoho sends a tag named (!).
        line(format!("FLAGS (\\Recent \\Seen (!)) UID 1 {}", text("tag"))),
        line(format!(
            "{} UID 2 MODSEQ (7) FLAGS (A]b  caf\u{e9} \\* )",
            text("odd) UID 9 (")
        )),
        line(format!("UID 3 FLAGS () {}", text("a\0b"))),
        line(format!("UID 4 FLAGS (\\Seen) X-NEW 1 {}", text("c"))),
        // The list never ends.
        line(format!("UID 5 FLAGS (\\Seen :( ) {}", text("d"))),
        // Over the limit.
        line(format!(
            "UID 6 FLAGS (\\Seen) {}",
            text(&"x".repeat(1 << 20))
        )),
        // Changes made just now to a message that was already returned.
        line("UID 1 FLAGS (a]b)".into()),
        line("UID 1 FLAGS () X-NEW 1".into()),
        // Broke ENVELOPE at iCloud and Proton, but does no harm in a header with a length.
        mail(7, "", "\"caf\u{e9}\" <a\"b> \\"),
        "TAG OK done\r\n".into(),
    ];
    let mut script = hello(true);
    script.push((
        SELECT,
        selected(42, 10, Some(9), "* FLAGS (\\Seen A]b (!))\r\n"),
    ));
    script.push((TEXTS, answer.concat()));
    let (mut imap, server) = peer(vec![script]);
    let page = shown(run(imap.page("INBOX", Position::Start, 20))).unwrap();
    assert_eq!(
        page.1,
        [
            r#"42/1 put tag {"$seen", "(!)"}"#,
            r#"42/2 put odd) UID 9 ( {"\\*", "a]b", "café"}"#,
            "42/3 put a b {}",
            "42/4 put (Aether could not read this message) {}",
            "42/5 put (Aether could not read this message) {}",
            r#"42/6 put (Aether could not read this message) {"$seen"}"#,
            r#"42/7 put "café" <a"b> \ {}"#,
        ]
    );
    drop(imap);
    server.join().unwrap();
}

#[test]
fn the_sender_and_the_time_come_with_the_subject() {
    let text = header(
        "From: =?utf-8?q?J=C3=BCrgen?= <j@example.test>\r\nSubject: =?utf-8?b?R3LDvMOfZQ==?=\r\n\r\n",
    );
    let line = |items: &str| format!("* 1 FETCH ({items} {text})\r\n");
    const TIME: &str = "INTERNALDATE \"17-Jul-1996 02:44:25 -0700\"";
    let answer = [
        line(&format!("UID 1 FLAGS () {TIME}")),
        // The library rejects these. (!) is no flag, and the last one has no time.
        line(&format!("UID 2 {TIME} FLAGS ((!))")),
        line(&format!("UID 3 FLAGS ((!)) {TIME}")),
        line("UID 4 FLAGS () INTERNALDATE \"yesterday\""),
        "TAG OK done\r\n".into(),
    ];
    let mut script = hello(true);
    script.push((SELECT, selected(42, 10, Some(9), "")));
    script.push((TEXTS, answer.concat()));
    let (mut imap, server) = peer(vec![script]);
    let page = run(imap.page("INBOX", Position::Start, 20)).unwrap();
    let times = [837_596_665, 837_596_665, 837_596_665, 0];
    assert_eq!(page.changes.len(), times.len());
    for ((id, item), received) in page.changes.into_iter().zip(times) {
        let Item::Put(text, envelope, _) = item else {
            panic!("{id}");
        };
        let expected = Envelope {
            sender: "Jürgen <j@example.test>".into(),
            subject: "Grüße".into(),
            received,
        };
        assert_eq!((&*text, envelope), ("Grüße", expected), "{id}");
    }
    drop(imap);
    server.join().unwrap();
}

#[test]
fn the_beginning_of_messages_is_fetched() {
    const FETCH: &str = "UID FETCH 1:6 (UID BODY.PEEK[]<0.20>)";
    let line = |items: &str| format!("* 1 FETCH ({items})\r\n");
    let answer = [
        // Another program reads a message meanwhile.
        line("UID 9 FLAGS (\\Seen)"),
        line("UID 2 BODY[]<0> {20}\r\nSubject: x\r\n\r\nlong t"),
        line("UID 1 BODY[]<0> {13}\r\nA: b\r\n\r\ntext\n"),
        // The library rejects this one, and the text could pass for an answer.
        line("UID 3 FLAGS ((!)) BODY[]<0> {14}\r\n)\r\n* 1 EXPUNGE"),
        line("UID 4 BODY[] NIL"),
        // Sends more than it was asked for. 6 is gone.
        line("UID 5 BODY[] {25}\r\nB: c\r\n\r\nmuch longer than 20"),
        "TAG OK done\r\n".into(),
    ];
    let mut script = hello(true);
    script.push((SELECT, selected(42, 10, Some(9), "")));
    script.push((FETCH, answer.concat()));
    script.push((
        "UID FETCH 1 (UID BODY.PEEK[]<0.20>)",
        "TAG NO broken\r\n".into(),
    ));
    let (mut imap, server) = peer(vec![script]);
    run(async {
        let ids: Vec<_> = (1..=6).map(|uid| format!("42/{uid:010}")).collect();
        let found = imap.bodies("INBOX", &ids, 20).await.unwrap();
        let expected = [
            (2, "Subject: x\r\n\r\nlong t", true),
            (1, "A: b\r\n\r\ntext\n", false),
            (3, ")\r\n* 1 EXPUNGE", false),
            (5, "B: c\r\n\r\nmuch longer ", true),
        ];
        let expected =
            expected.map(|(uid, text, cut)| (format!("42/{uid:010}"), Body::Raw(text.into(), cut)));
        assert_eq!(found, expected);
        let broken = imap.bodies("INBOX", &ids[..1], 20).await;
        assert_eq!(broken, Err(Failure::Interrupted));
        // The UIDs would name other messages.
        for ids in [
            ["41/0000000001", "41/0000000002"],
            ["42/0000000001", "41/0000000001"],
        ] {
            let old = imap.bodies("INBOX", &ids.map(str::to_owned), 20).await;
            assert_eq!(old, Err(Failure::Expired));
        }
    });
    drop(imap);
    server.join().unwrap();
}

/// An answer to a question for a piece of message 3.
fn piece(section: &str, from: usize, text: &str) -> String {
    let length = text.len();
    format!("* 1 FETCH (UID 3 BODY[{section}]<{from}> {{{length}}}\r\n{text})\r\nTAG OK done\r\n")
}

#[test]
fn files_behind_a_long_one_are_found_by_asking_for_the_next_number() {
    let begin = "Content-Type: multipart/mixed; boundary=m\r\n\r\n--m\r\n\r\ntext\r\n--m\r\n\
        Content-Type: image/png; name=long.png\r\nContent-Transfer-Encoding: base64\r\n\r\n";
    let begin = begin.to_owned() + &"QUJD".repeat(TEXT_BYTES as usize);
    let begin = &begin[..TEXT_BYTES as usize];
    let file = |name: &str| {
        format!("Content-Type: a/b; name={name}\r\nContent-ID: <{name}@example.test>\r\n\r\n")
    };
    let mut script = hello(true);
    script.push((SELECT, selected(42, 10, Some(9), "")));
    script.push((
        "UID FETCH 3 (UID RFC822.SIZE BODY.PEEK[]<0.262144>)",
        piece("", 0, begin).replace("UID 3", "UID 3 RFC822.SIZE 9000000"),
    ));
    let group = "Content-Type: multipart/mixed; boundary=g\r\n\r\n";
    for (question, section, answer) in [
        (
            "UID FETCH 3 (UID BODY.PEEK[3.MIME]<0.8192>)",
            "3.MIME",
            group.to_owned(),
        ),
        (
            "UID FETCH 3 (UID BODY.PEEK[3.1.MIME]<0.8192>)",
            "3.1.MIME",
            file("inner"),
        ),
        (
            "UID FETCH 3 (UID BODY.PEEK[3.2.MIME]<0.8192>)",
            "3.2.MIME",
            String::new(),
        ),
        (
            "UID FETCH 3 (UID BODY.PEEK[4.MIME]<0.8192>)",
            "4.MIME",
            file("last"),
        ),
    ] {
        script.push((question, piece(section, 0, &answer)));
    }
    let none = "* 1 FETCH (UID 3 BODY[5.MIME] NIL)\r\nTAG OK done\r\n";
    script.push(("UID FETCH 3 (UID BODY.PEEK[5.MIME]<0.8192>)", none.into()));
    script.push((
        "UID FETCH 4 (UID RFC822.SIZE BODY.PEEK[]<0.262144>)",
        "TAG OK done\r\n".into(),
    ));
    let (mut imap, server) = peer(vec![script]);
    run(async {
        let found = imap.files("INBOX", "42/0000000003").await.unwrap().unwrap();
        assert_eq!(found[2].cid.as_deref(), Some("last@example.test"));
        let file = |file: File| {
            assert_eq!((file.most, file.attachment.size), (9_000_000, None));
            format!("{} {}", file.part, file.attachment.name)
        };
        let found: Vec<_> = found.into_iter().map(file).collect();
        assert_eq!(
            found,
            ["base64 2 long.png", "none 3.1 inner", "none 4 last"]
        );
        assert_eq!(imap.files("INBOX", "42/0000000004").await, Ok(None));
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn a_server_may_refuse_to_tell_about_a_part_that_does_not_exist() {
    let begin = "Content-Type: multipart/mixed; boundary=m\r\n\r\n--m\r\n\
        Content-Type: image/png; name=long.png\r\nContent-Transfer-Encoding: base64\r\n\r\n";
    let begin = begin.to_owned() + &"QUJD".repeat(TEXT_BYTES as usize);
    let begin = piece("", 0, &begin[..TEXT_BYTES as usize]);
    let begin = begin.replace("UID 3", "UID 3 RFC822.SIZE 9000000");
    let mut script = hello(true);
    script.push((SELECT, selected(42, 10, Some(9), "")));
    // Gmail's answer, and one that only holds for now. That one must not hide a file.
    for refusal in ["NO refused", "NO [UNAVAILABLE] later"] {
        script.push((
            "UID FETCH 3 (UID RFC822.SIZE BODY.PEEK[]<0.262144>)",
            begin.clone(),
        ));
        script.push((
            "UID FETCH 3 (UID BODY.PEEK[2.MIME]<0.8192>)",
            format!("TAG {refusal}\r\n"),
        ));
    }
    // For a file that was listed, no refusal means that it does not exist.
    script.push((
        "UID FETCH 3 (UID BODY.PEEK[1]<0.1024000>)",
        "TAG NO refused\r\n".into(),
    ));
    let (mut imap, server) = peer(vec![script]);
    run(async {
        let found = imap.files("INBOX", "42/0000000003").await.unwrap().unwrap();
        let names: Vec<_> = found.iter().map(|file| &*file.attachment.name).collect();
        assert_eq!(names, ["long.png"]);
        let later = imap.files("INBOX", "42/0000000003").await;
        assert_eq!(later, Err(Failure::Interrupted));
        let piece = imap.piece("INBOX", "42/0000000003", "base64 1", 0).await;
        assert_eq!(piece, Err(Failure::Interrupted));
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn a_file_goes_on_where_the_connection_broke() {
    // Two signs of a group of four are left over at the end of the first piece.
    let line = "QUJDREVG".repeat(9) + "\r\n";
    let sent = line.repeat(PIECE / line.len() + 10);
    let used = PIECE / line.len() * line.len() + (PIECE % line.len()) / 4 * 4;
    assert_ne!(used, PIECE);
    let start = || {
        let mut script = hello(true);
        script.push((SELECT, selected(42, 10, Some(9), "")));
        script
    };
    let mut first = start();
    let flags = "* 1 FETCH (UID 3 FLAGS (\\Seen))\r\n";
    let question = "UID FETCH 3 (UID BODY.PEEK[2]<0.1024000>)";
    first.push((question, flags.to_owned() + &piece("2", 0, &sent[..PIECE])));
    let next: &str = format!("UID FETCH 3 (UID BODY.PEEK[2]<{used}.1024000>)").leak();
    // The connection ends in the middle of the answer.
    first.push((next, piece("2", used, &sent[used..])[..500].to_owned()));
    let mut second = start();
    // The library rejects the keyword.
    let odd = piece("2", used, &sent[used..]).replace("UID 3", "UID 3 FLAGS ((!))");
    second.push((next, odd));
    // Another place than the one that was asked for, and more than was asked for.
    second.push((next, piece("2", 0, "QUJD")));
    let long = "* 1 FETCH (UID 3 BODY[2]<0> {1024001}\r\n";
    let long = format!("{long}{})\r\nTAG OK done\r\n", "A".repeat(PIECE + 1));
    let mut third = start();
    third.push((question, long));
    let mut fourth = start();
    // There is no such part, and then no such message.
    let missing = "UID FETCH 3 (UID BODY.PEEK[7]<0.1024000>)";
    fourth.push((
        missing,
        "* 1 FETCH (UID 3 BODY[7] NIL)\r\nTAG OK done\r\n".into(),
    ));
    fourth.push((missing, "TAG OK done\r\n".into()));
    let (mut imap, server) = peer(vec![first, second, third, fourth]);
    run(async {
        let id = "42/0000000003";
        let begin = imap
            .piece("INBOX", id, "base64 2", 0)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((begin.next, begin.damaged), (Some(used as u64), false));
        let broken = imap.piece("INBOX", id, "base64 2", used as u64).await;
        assert_eq!(broken, Err(Failure::Interrupted));
        imap.disconnect();
        let end = imap.piece("INBOX", id, "base64 2", used as u64).await;
        let end = end.unwrap().unwrap();
        assert_eq!((end.next, end.damaged), (None, false));
        let file = [begin.bytes, end.bytes].concat();
        assert!(file == "ABCDEF".repeat(sent.len() / line.len() * 9).as_bytes());
        for from in [used as u64, 0] {
            let wrong = imap.piece("INBOX", id, "base64 2", from).await;
            assert_eq!(wrong, Err(Failure::Protocol), "{from}");
            imap.disconnect();
        }
        let empty = Piece {
            bytes: Vec::new(),
            next: None,
            damaged: false,
        };
        assert_eq!(imap.piece("INBOX", id, "none 7", 0).await, Ok(Some(empty)));
        assert_eq!(imap.piece("INBOX", id, "none 7", 0).await, Ok(None));
        // Nothing is asked for these.
        for (part, from) in [("none 7]", 0), ("none 7", 1 << 32)] {
            let wrong = imap.piece("INBOX", id, part, from).await;
            assert_eq!(wrong, Err(Failure::Protocol));
        }
        let old = imap.piece("INBOX", "41/0000000003", "none 7", 0).await;
        assert_eq!(old, Err(Failure::Expired));
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn an_answer_without_a_certain_uid_deletes_nothing() {
    let bench = Bench::new();
    for (account, line) in (1..).zip([
        // Keywords with a bracket. The UID is 7 and not 9.
        "* 1 FETCH (FLAGS (a) UID 9) UID 7)\r\n",
        "* 1 FETCH (FLAGS (a]b) UID 9 FLAGS (c) UID 7)\r\n",
        "* 1 FETCH (FLAGS (a]b) UID 7 FLAGS (c))\r\n",
        "* 1 FETCH (X-NEW 1 UID 7 FLAGS ())\r\n",
        "* 1 FETCH (UID 0 FLAGS ())\r\n",
        // Without a length, the subject itself could go on like this.
        "* 1 FETCH (UID 7 FLAGS () BODY[HEADER.FIELDS (SUBJECT)] \"a\r\n* 1 EXPUNGE\r\n* OK \")\r\n",
        "* 1 FETCH (UID 7 FLAGS () BODY[HEADER.FIELDS (SUBJECT)] \"a] {0}\r\n\")\r\n",
        "* VANISHED x\r\n",
    ]) {
        let mut script = hello(false);
        script.push(folder(10, 2));
        script.push((FLAGS, line.to_owned() + &list(&[(9, "")])));
        let (mut imap, server) = peer(vec![script]);
        let db = bench.db(account);
        run(async {
            let scope = store(&db, &[7, 9]).await;
            let result = pull(&db, &mut imap, "INBOX", scope).await;
            assert_eq!(result, Err(Stop::Server(Failure::Protocol)), "{line}");
            assert_eq!(stored(&db, scope).await, ["42/7", "42/9"], "{line}");
        });
        drop(imap);
        server.join().unwrap();
    }
}

#[test]
fn a_list_with_odd_flags_is_compared_and_flags_that_cannot_be_read_stay() {
    let mut script = hello(false);
    script.extend([
        folder(10, 3),
        (FLAGS, list(&[(4, "\\Flagged"), (7, ""), (8, "")])),
        folder(10, 3),
        (
            FLAGS,
            "* 1 FETCH (UID 4 FLAGS (:( :( ))\r\n* 2 FETCH (FLAGS (\\Seen (!)) UID 7)\r\n"
                .to_owned()
                + &list(&[(8, "")]),
        ),
        (END, String::new()),
    ]);
    let (mut imap, server) = peer(vec![script]);
    imap.compare_every = Duration::ZERO;
    let bench = Bench::new();
    let db = bench.db(1);
    run(async {
        let scope = store(&db, &[4, 7, 8]).await;
        for expected in [
            ["42/4 $flagged", "42/7", "42/8"],
            ["42/4 $flagged", "42/7 $seen (!)", "42/8"],
        ] {
            pull(&db, &mut imap, "INBOX", scope).await.unwrap();
            assert_eq!(stored(&db, scope).await, expected);
        }
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn a_changed_flag_on_a_placeholder_costs_no_scan() {
    let mut script = hello_unconfirmed();
    script.extend([
        counted(10, 9, 3),
        (FLAGS, list(&[(4, ""), (6, "\\Seen"), (8, "")])),
        (
            "UID FETCH 6 (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)]<0.8192>)",
            "TAG OK done\r\n".into(),
        ),
        counted(10, 12, 3),
        (
            "UID FETCH 1:9 (UID FLAGS) (CHANGEDSINCE 9)",
            list(&[(6, "\\Flagged")]),
        ),
        (END, String::new()),
    ]);
    let (mut imap, server) = peer(vec![script]);
    let bench = Bench::new();
    let db = bench.db(1);
    run(async {
        let cursor = format!("42 9 10 2 {}", since_1970().as_secs());
        let scope = store_at(&db, &[4, 8], cursor).await;
        let own = Operation {
            id: [1; 16],
            payload: b"+$flagged 42/0000000008".to_vec(),
        };
        let queue = move |store: &mut Store| store.enqueue(&store.checkpoint(scope)?, &own);
        db.ask(queue).await.unwrap();
        for flag in ["$seen", "$flagged"] {
            pull(&db, &mut imap, "INBOX", scope).await.unwrap();
            let now = stored(&db, scope).await;
            assert_eq!(now, ["42/4", &format!("42/6 {flag}"), "42/8"]);
            assert_eq!(unread(&db, scope).await, ["42/6"]);
        }
        // A scan would have handed the queued change to the user.
        let left = db.ask(move |store| store.outstanding(scope)).await.unwrap();
        assert_eq!(left.unwrap().1, OperationState::Pending);
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn a_flag_that_changed_back_after_a_lost_comparison_is_noticed() {
    let mut lost = hello(false);
    let half = listed(&[(1, "\\Seen"), (2, ""), (3, ""), (4, ""), (5, "")]);
    lost.extend([folder(10, 6), (FLAGS, half)]);
    let mut again = hello(false);
    let same = [(1, ""), (2, ""), (3, ""), (4, ""), (5, ""), (6, "")];
    again.extend([folder(10, 6), (FLAGS, list(&same)), (END, String::new())]);
    let (mut imap, server) = peer(vec![lost, again]);
    let bench = Bench::new();
    let db = bench.db(1);
    run(async {
        let scope = store(&db, &[1, 2, 3, 4, 5, 6]).await;
        let result = pull(&db, &mut imap, "INBOX", scope).await;
        assert_eq!(result, Err(Stop::Server(Failure::Interrupted)));
        // The first window was committed.
        assert_eq!(stored(&db, scope).await[0], "42/1 $seen");
        imap.disconnect();
        pull(&db, &mut imap, "INBOX", scope).await.unwrap();
        assert_eq!(stored(&db, scope).await[0], "42/1");
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn a_change_reported_out_of_turn_deletes_nothing_and_is_compared_again() {
    let mut script = hello(false);
    // The list starts with a change to its last message. Then the first one changes, once named
    // and once by its position only.
    let mixed = [
        (8, "\\Seen"),
        (4, ""),
        (7, ""),
        (8, "\\Seen"),
        (4, "\\Seen"),
    ];
    let position = "* 1 FETCH (FLAGS (\\Seen))\r\n";
    let same = [(4, "\\Seen"), (7, ""), (8, "\\Seen")];
    script.extend([
        folder(10, 3),
        (FLAGS, listed(&mixed) + position + "TAG OK done\r\n"),
        folder(10, 3),
        (FLAGS, list(&same)),
        folder(10, 3),
        (END, String::new()),
    ]);
    let (mut imap, server) = peer(vec![script]);
    let bench = Bench::new();
    let db = bench.db(1);
    run(async {
        let scope = store(&db, &[4, 7, 8]).await;
        pull(&db, &mut imap, "INBOX", scope).await.unwrap();
        assert_eq!(stored(&db, scope).await, ["42/4", "42/7", "42/8 $seen"]);
        for _ in 0..2 {
            pull(&db, &mut imap, "INBOX", scope).await.unwrap();
            let now = stored(&db, scope).await;
            assert_eq!(now, ["42/4 $seen", "42/7", "42/8 $seen"]);
        }
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn a_message_that_is_not_stored_is_fetched_and_one_that_is_not_sent_gets_a_placeholder() {
    let mut script = hello(false);
    let mut all = [1, 2, 3, 4, 5, 6, 8, 9].map(|uid| (uid, ""));
    all[0].1 = "\\Flagged";
    script.extend([
        folder(10, 8),
        (FLAGS, list(&all)),
        // At most three changes in a page.
        (
            "UID FETCH 1:3 (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)]<0.8192>)",
            list(&[(1, "")]),
        ),
        (
            "UID FETCH 5:6,9 (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)]<0.8192>)",
            mail(6, "\\Seen", "new") + &mail(9, "", "new") + "TAG OK done\r\n",
        ),
        folder(10, 8),
        (END, String::new()),
    ]);
    let (mut imap, server) = peer(vec![script]);
    let bench = Bench::new();
    let db = bench.db(1);
    run(async {
        let scope = store(&db, &[4, 8]).await;
        for _ in 0..2 {
            pull(&db, &mut imap, "INBOX", scope).await.unwrap();
            let now = stored(&db, scope).await;
            let first = ["42/1 $flagged", "42/2", "42/3", "42/4", "42/5"];
            assert_eq!(now[..5], first);
            assert_eq!(now[5..], ["42/6 $seen", "42/8", "42/9"]);
        }
        assert_eq!(unread(&db, scope).await, ["42/1", "42/2", "42/3", "42/5"]);
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn an_empty_folder_and_one_with_old_ids_end_up_current() {
    let mut empty = hello(false);
    // Nothing to list, before and after the scan.
    empty.extend([folder(1, 0), folder(1, 0), (END, String::new())]);
    let mut script = hello(false);
    script.extend([
        folder(10, 1),
        (TEXTS, mail(4, "", "a") + "TAG OK done\r\n"),
        folder(10, 1),
        (FLAGS, list(&[(4, "")])),
        (END, String::new()),
    ]);
    let (mut imap, server) = peer(vec![empty, script]);
    let bench = Bench::new();
    let (db, old) = (bench.db(1), bench.db(2));
    run(async {
        let scope = db.ask(|store| store.bind(1, "INBOX")).await.unwrap();
        pull(&db, &mut imap, "INBOX", scope).await.unwrap();
        assert_eq!(stored(&db, scope).await, [""; 0]);

        let before = move |store: &mut Store| {
            let scope = store.bind(2, "INBOX")?;
            let base = store.checkpoint(scope)?;
            let put = Change::Put {
                id: "42/4",
                body: "a",
                envelope: &Envelope::default(),
                marks: &Marks::default(),
            };
            store.apply(&base, Page::Complete("42 0 10 77".into()), &[put])?;
            Ok(scope)
        };
        let scope = old.ask(before).await.unwrap();
        pull(&old, &mut imap, "INBOX", scope).await.unwrap();
        assert_eq!(stored(&old, scope).await, ["42/4"]);
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn only_an_answer_that_shows_the_flag_confirms_a_write() {
    use Refusal::{Forbidden, Invalid, Unsupported};
    const ADD: &str = "UID STORE 7 +FLAGS (\\Seen)";
    let open = || selected(42, 10, Some(9), "");
    let limited =
        |flags: &str| open().replace("TAG", &format!("* OK [PERMANENTFLAGS ({flags})] d\r\nTAG"));
    let seen = "* 1 FETCH (UID 7 FLAGS (\\Seen))\r\n";
    let cases = [
        (
            "$seen",
            open(),
            Some((ADD, format!("{seen}TAG OK done\r\n"))),
            Written::Done,
        ),
        // The library rejects this one.
        (
            "$seen",
            open(),
            Some((
                ADD,
                "* 1 FETCH (FLAGS (\\Seen (!)) UID 7)\r\nTAG OK done\r\n".into(),
            )),
            Written::Done,
        ),
        // Its list of flags may go on after the first bracket.
        (
            "$seen",
            open(),
            Some((
                ADD,
                "* 1 FETCH (UID 7 FLAGS (\\Seen a) b))\r\nTAG OK done\r\n".into(),
            )),
            Written::Unknown,
        ),
        // Also the answer for a message that is gone.
        (
            "$seen",
            open(),
            Some((ADD, "TAG OK done\r\n".into())),
            Written::Unknown,
        ),
        (
            "$seen",
            open(),
            Some((
                ADD,
                "* 1 FETCH (UID 8 FLAGS (\\Seen))\r\nTAG OK done\r\n".into(),
            )),
            Written::Unknown,
        ),
        // The connection ends before the result.
        ("$seen", open(), Some((ADD, seen.into())), Written::Unknown),
        (
            "$seen",
            open(),
            Some((ADD, "TAG NO failed\r\n".into())),
            Written::Unknown,
        ),
        (
            "$seen",
            open(),
            Some((ADD, "TAG NO [NOPERM] no\r\n".into())),
            Written::Refused(Forbidden),
        ),
        (
            "$seen",
            open(),
            Some((ADD, "TAG BAD what\r\n".into())),
            Written::Refused(Invalid),
        ),
        (
            "$seen",
            open().replace("WRITE", "ONLY"),
            None,
            Written::Refused(Forbidden),
        ),
        (
            "$seen",
            limited("\\Flagged \\*"),
            None,
            Written::Refused(Unsupported),
        ),
        (
            "work",
            limited("\\Seen"),
            None,
            Written::Refused(Unsupported),
        ),
        (
            "work",
            limited("\\Seen \\*"),
            Some((
                "UID STORE 7 +FLAGS (work)",
                "* 1 FETCH (UID 7 FLAGS (Work))\r\nTAG OK done\r\n".into(),
            )),
            Written::Done,
        ),
        // The UID belongs to another epoch now. Nothing is sent.
        (
            "$seen",
            selected(43, 10, Some(9), ""),
            None,
            Written::NotSent(Failure::Expired),
        ),
        (
            "$seen",
            "TAG NO gone\r\n".into(),
            None,
            Written::NotSent(Failure::AccessLost),
        ),
    ];
    for (n, (flag, open, store, expected)) in cases.into_iter().enumerate() {
        let mut script = hello(true);
        script.push((SELECT, open));
        script.extend(store);
        let (mut imap, server) = peer(vec![script]);
        let change = Mutation {
            id: "42/7".into(),
            flag: flag.into(),
            on: true,
        };
        assert_eq!(run(imap.write("INBOX", &change)), expected, "{n}");
        server.join().unwrap();
    }
    let (mut imap, _server) = peer(vec![]);
    for (id, flag) in [
        ("7", "$seen"),
        ("42/0", "$seen"),
        ("42/7", "\\deleted"),
        ("42/7", "a b"),
    ] {
        let change = Mutation {
            id: id.into(),
            flag: flag.into(),
            on: true,
        };
        // An unreachable server shows that the flag is checked before anything is sent.
        let written = run(imap.write("INBOX", &change));
        let unsent = matches!(written, Written::Refused(Invalid) | Written::NotSent(_));
        assert!(unsent, "{id} {flag}");
    }
}

#[test]
fn a_lost_write_is_read_back_on_a_new_connection() {
    let mut lost = hello(true);
    lost.push((SELECT, selected(42, 10, Some(9), "")));
    lost.push(("UID STORE 7 -FLAGS (\\Seen)", String::new()));
    let mut check = hello(true);
    check.push((SELECT, selected(42, 10, Some(9), "")));
    let read = "UID FETCH 7 (UID FLAGS)";
    let flags = "* 1 FETCH (UID 7 FLAGS (\\Flagged) MODSEQ (10))\r\nTAG OK done\r\n";
    check.push((read, flags.into()));
    check.push((read, "TAG OK done\r\n".into()));
    let (mut imap, server) = peer(vec![lost, check]);
    run(async {
        let change = Mutation {
            id: "42/7".into(),
            flag: "$seen".into(),
            on: false,
        };
        assert_eq!(imap.write("INBOX", &change).await, Written::Unknown);
        imap.disconnect();
        let marks = imap.observe("INBOX", "42/7").await.unwrap().unwrap();
        assert_eq!(Vec::from_iter(marks.flags), ["$flagged"]);
        assert_eq!(imap.observe("INBOX", "42/7").await, Ok(None));
        assert_eq!(imap.observe("INBOX", "41/7").await, Err(Failure::Expired));
    });
    server.join().unwrap();
}

#[test]
fn the_copy_of_a_sent_message_is_filed_once() {
    let message = b"Message-ID:<a@b.test>\r\n\r\nHi";
    let folders = |list: &[&str]| {
        let mut script = hello(false);
        let list: String = list.iter().map(|one| format!("* LIST {one}\r\n")).collect();
        script.push(("LIST \"\" *", format!("{list}TAG OK done\r\n")));
        script
    };
    let one = ["() \"/\" INBOX", "(\\Sent) \"/\" Gesendet"];
    let append = |answer: &str| {
        vec![
            ("APPEND Gesendet (\\Seen) {27}", "+ go\r\n".to_owned()),
            ("Message-ID:<a@b.test>", String::new()),
            (BLANK, String::new()),
            ("Hi", format!("* 4 EXISTS\r\nTAG {answer}\r\n")),
        ]
    };
    let search = |found: &str| {
        let find = "UID SEARCH HEADER Message-ID <a@b.test>";
        vec![
            ("SELECT Gesendet", selected(7, 9, None, "")),
            (find, format!("* SEARCH{found}\r\nTAG OK done\r\n")),
        ]
    };
    let mut script = folders(&one);
    script.extend(append("OK [APPENDUID 7 9] done"));
    // The answer to an earlier try was lost, but not the message.
    script.extend(search(" 9"));
    // Or the message too.
    script.extend(search(""));
    script.extend(append("OK done"));
    script.extend(append("NO [UNAVAILABLE] later"));
    script.extend(append("NO [OVERQUOTA] full"));
    // It does not even want to see it.
    let refused = "TAG NO [OVERQUOTA] full\r\n".to_owned();
    script.push(("APPEND Gesendet (\\Seen) {27}", refused));
    script.push((END, String::new()));
    let (mut imap, server) = peer(vec![script]);
    run(async {
        imap.folders().await.unwrap();
        for (again, expected) in [
            (false, Ok(true)),
            (true, Ok(true)),
            (true, Ok(true)),
            (false, Err(Failure::Interrupted)),
            (false, Ok(false)),
            (false, Ok(false)),
        ] {
            assert_eq!(imap.keep(message, again).await, expected);
        }
    });
    drop(imap);
    server.join().unwrap();

    // None, or nobody knows which.
    let two = ["() \"/\" Sent", "() \"/\" \"Sent Items\""];
    for list in [&one[..1], &two] {
        let mut script = folders(list);
        script.push((END, String::new()));
        let (mut imap, server) = peer(vec![script]);
        run(async {
            imap.folders().await.unwrap();
            assert_eq!(imap.keep(message, false).await, Ok(false));
        });
        drop(imap);
        server.join().unwrap();
    }
}

#[test]
fn the_answer_to_the_password_decides_and_it_is_sent_once() {
    use Failure::{Interrupted, LoginRefused, Protocol};
    let greeting = |text: &str| vec![("", format!("{text}\r\n")), (END, String::new())];
    let offer = |list: &str| {
        let answer = format!("* CAPABILITY IMAP4rev1 {list}\r\nTAG OK done\r\n");
        vec![("", "* OK ready\r\n".to_owned()), ("CAPABILITY", answer)]
    };
    let answered = |answer: &str| {
        let mut script = offer("SASL-IR AUTH=PLAIN");
        script.extend([(LOGIN, format!("{answer}\r\n")), (END, String::new())]);
        script
    };
    let mut only_oauth = offer("LOGINDISABLED SASL-IR AUTH=XOAUTH2");
    only_oauth.push((END, String::new()));
    let mut cases = vec![
        (greeting("* PREAUTH ready"), Protocol),
        (greeting("* BYE busy"), Interrupted),
        (greeting("nonsense"), Protocol),
        (only_oauth, LoginRefused),
        // The library would answer this with the password again.
        (answered("+ eyJzdGF0dXMiOiI0MDAifQ=="), LoginRefused),
        (answered("OTHER OK done"), Protocol),
        (answered("* BYE too many connections"), Interrupted),
    ];
    for (code, failure) in [
        ("", LoginRefused),
        ("[AUTHENTICATIONFAILED] ", LoginRefused),
        ("[AUTHORIZATIONFAILED] ", LoginRefused),
        ("[EXPIRED] ", LoginRefused),
        ("[PRIVACYREQUIRED] ", LoginRefused),
        ("[CONTACTADMIN] ", LoginRefused),
        ("[ALERT] ", LoginRefused),
        ("[UNAVAILABLE] ", Interrupted),
        ("[INUSE] ", Interrupted),
        ("[LIMIT] ", Interrupted),
        ("[SERVERBUG] ", Interrupted),
    ] {
        cases.push((answered(&format!("TAG NO {code}no")), failure));
    }
    cases.push((answered("TAG BAD what"), LoginRefused));
    // The connection ends instead of an answer.
    let mut lost = answered("");
    lost.truncate(2);
    lost.push((LOGIN, String::new()));
    cases.push((lost, Interrupted));
    for (script, failure) in cases {
        let case = format!("{:?}", script[script.len().saturating_sub(2)]);
        let (mut imap, server) = peer(vec![script]);
        assert_eq!(run(imap.folders()), Err(failure), "{case}");
        drop(imap);
        assert!(server.join().is_ok(), "{case}");
    }

    // Without SASL-IR the server has to ask first. It may add what it likes before its OK.
    let mut script = offer("AUTH=PLAIN");
    script.extend([
        ("AUTHENTICATE PLAIN", "+ \r\n".to_owned()),
        (
            LOGIN.rsplit(' ').next().unwrap(),
            "* CAPABILITY IMAP4rev1 IDLE\r\n* OK [ALERT] hi\r\nTAG OK [CAPABILITY IMAP4rev1] in\r\n"
                .into(),
        ),
        ("CAPABILITY", "* CAPABILITY IMAP4rev1\r\nTAG OK done\r\n".into()),
        ("LIST \"\" *", "* LIST () \"/\" INBOX\r\nTAG OK done\r\n".into()),
    ]);
    let (mut imap, server) = peer(vec![script]);
    assert_eq!(run(imap.folders()).unwrap(), ["INBOX"]);
    server.join().unwrap();
}

#[test]
fn a_server_without_a_trusted_certificate_never_gets_the_password() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let mut stream = encrypt(&listener.accept().unwrap().0);
        let _ = stream.write_all(b"* OK ready\r\n");
        let mut received = Vec::new();
        let _ = stream.read_to_end(&mut received);
        received
    });
    // The certificate is for another name.
    let mut imap = imap("127.0.0.1", port);
    assert_eq!(run(imap.folders()), Err(Failure::Untrusted));
    assert_eq!(server.join().unwrap(), b"");
}

#[test]
fn a_connection_that_died_since_the_last_round_is_noticed_soon() {
    let mut script = hello(false);
    script.push((LIST, "* LIST () \"/\" INBOX\r\nTAG OK done\r\n".into()));
    // Reads the command and stays silent.
    script.extend([(LIST, String::new()), (END, String::new())]);
    let (mut imap, server) = peer(vec![script]);
    run(async {
        assert!(imap.folders().await.is_ok());
        let start = Instant::now();
        assert_eq!(imap.folders().await, Err(Failure::Interrupted));
        assert!(start.elapsed() < 2 * CONNECT_LIMIT);
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn a_connection_that_dies_during_an_answer_is_noticed_soon() {
    let begin = |rest: String| {
        let mut script = hello(false);
        script.push((SELECT, selected(42, 100, None, "")));
        script.push((ALL, mail(3, "", "first") + &rest));
        script
    };
    let mut dead = begin(String::new());
    dead.push((END, String::new()));
    let (mut imap, server) = peer(vec![dead, begin("TAG OK done\r\n".into())]);
    run(async {
        let start = Instant::now();
        let page = imap.page("INBOX", Position::Start, PAGE).await;
        assert_eq!(shown(page), Err(Failure::Interrupted));
        assert!(start.elapsed() < 2 * ANSWER_LIMIT);
        imap.disconnect();
        let page = shown(imap.page("INBOX", Position::Start, PAGE).await).unwrap();
        assert_eq!(page.1, ["42/3 put first {}"]);
    });
    server.join().unwrap();
}

#[test]
fn a_slow_answer_and_a_slow_upload_are_waited_for() {
    let mut script = hello(false);
    let list = "* LIST () \"/\" INBOX\r\n* LIST (\\Sent) \"/\" Sent\r\nTAG OK done\r\n";
    script.extend([
        (LIST, list.into()),
        ("APPEND Sent (\\Seen) {2}", "+ go\r\n".into()),
        ("Hi", String::new()),
        // Longer than an answer may take.
        (PAUSE, String::new()),
        (PAUSE, "TAG OK done\r\n".into()),
        (SELECT, selected(42, 100, None, "")),
        // As long, but never silent for that long.
        (ALL, mail(3, "", "first")),
        (PAUSE, mail(70, "", "second")),
        (PAUSE, "TAG OK done\r\n".into()),
    ]);
    let (mut imap, server) = peer(vec![script]);
    run(async {
        imap.folders().await.unwrap();
        assert_eq!(imap.keep(b"Hi", false).await, Ok(true));
        let page = shown(imap.page("INBOX", Position::Start, PAGE).await).unwrap();
        assert_eq!(page.1, ["42/3 put first {}", "42/70 put second {}"]);
    });
    server.join().unwrap();
}

#[test]
fn only_folders_that_open_are_listed() {
    let mut script = hello(false);
    let list = "* LIST () \"/\" inbox\r\n* LIST (\\Noselect) \"/\" Lists\r\n\
        * LIST (\\NonExistent) \"/\" Old\r\n* LIST () \"/\" \"Lists/A &- B\"\r\nTAG OK done\r\n";
    script.push(("LIST \"\" *", list.into()));
    script.push(("SELECT \"Lists/A &- B\"", "TAG NO gone\r\n".into()));
    let (mut imap, server) = peer(vec![script]);
    run(async {
        let folders = imap.folders().await.unwrap();
        assert_eq!(folders, ["INBOX", "Lists/A &- B"]);
        let page = imap.page(&folders[1], Position::Start, PAGE).await;
        assert_eq!(shown(page), Err(Failure::AccessLost));
    });
    server.join().unwrap();
}

#[test]
fn the_inbox_comes_first_and_the_folder_with_everything_last() {
    let mut script = hello(false);
    let list = "* LIST () \"/\" Another\r\n* LIST (\\All) \"/\" \"[Gmail]/All Mail\"\r\n\
        * LIST (\\Trash) \"/\" \"[Gmail]/Trash\"\r\n* LIST () \"/\" INBOX\r\nTAG OK done\r\n";
    script.push((LIST, list.into()));
    let (mut imap, server) = peer(vec![script]);
    let folders = run(imap.folders()).unwrap();
    let expected = ["INBOX", "Another", "[Gmail]/Trash", "[Gmail]/All Mail"];
    assert_eq!(folders, expected);
    server.join().unwrap();
}

/// A folder with 14 messages, so its list comes in three parts.
fn long(next: u32) -> (&'static str, String) {
    let folder = selected(42, next, None, "").replace("* 3 EXISTS", "* 14 EXISTS");
    (SELECT, folder)
}

/// The request for a part.
fn part(first: u32, last: u32) -> &'static str {
    let items = "UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)]<0.8192>";
    format!("UID FETCH {first}:{last} ({items})").leak()
}

#[test]
fn a_scan_comes_in_parts_and_others_may_ask_in_between() {
    const PARTS: &str = "FETCH 6,12 UID";
    const DONE: &str = "TAG OK done\r\n";
    let mails = |uids: &[u32]| -> String {
        let mails = uids.iter().map(|uid| mail(*uid, "", &format!("m{uid}")));
        mails.collect()
    };
    let ends = |uids: [u32; 2]| {
        let [a, b] = uids;
        format!("* 6 FETCH (UID {a})\r\n* 12 FETCH (UID {b})\r\n{DONE}")
    };
    let mut script = hello(false);
    script.extend([
        // Most of the messages are at the end, behind a long gap.
        long(9001),
        (PARTS, ends([8001, 8900])),
        // The rest of this part is read and dropped, with a change that somebody else made.
        (
            part(1, 8001),
            mails(&[2, 7, 11]) + "* 9 FETCH (UID 8500 FLAGS (\\Seen))\r\n" + &mails(&[8000, 8001]),
        ),
        ("", DONE.into()),
        // In the same folder, which does not have to be opened again.
        (
            "UID FETCH 2 (UID FLAGS)",
            "* 1 FETCH (UID 2 FLAGS (\\Seen))\r\n".to_owned() + DONE,
        ),
        (part(8, 8001), mails(&[11, 8000, 8001]) + DONE),
        // All of the next part was deleted meanwhile, so the page goes on in the one after it.
        (part(8002, 8900), DONE.into()),
        (
            part(8901, 9000),
            mails(&[8950, 8960]) + "* 15 EXISTS\r\n" + &mails(&[8970]),
        ),
        ("", DONE.into()),
        // In another folder. The new message is in the last part then.
        ("SELECT Other", selected(5, 10, None, "")),
        (
            "UID STORE 3 +FLAGS (\\Seen)",
            "* 1 FETCH (UID 3 FLAGS (\\Seen))\r\n".to_owned() + DONE,
        ),
        long(9002),
        // Without an answer to this, all of the rest is one part.
        (PARTS, "TAG NO not now\r\n".into()),
        (part(8961, 9001), mails(&[8970, 9001]) + DONE),
    ]);
    let (mut imap, server) = peer(vec![script]);
    run(async {
        let page = async |imap: &mut Imap, from: Position<'_>, limit| {
            let (coverage, changes) = shown(imap.page("INBOX", from, limit).await).unwrap();
            let id = |change: &String| change.split_once(' ').unwrap().0.to_owned();
            (coverage, changes.iter().map(id).collect::<Vec<_>>())
        };
        let (at, ids) = page(&mut imap, Position::Start, 2).await;
        assert_eq!(
            (&*at, ids),
            ("part 42 0 8 2 0", vec!["42/2".into(), "42/7".into()])
        );
        let marks = imap.observe("INBOX", "42/2").await.unwrap().unwrap();
        assert!(marks.flags.contains("$seen"));

        let (at, ids) = page(&mut imap, Position::Resume("42 0 8 2 0"), 5).await;
        assert_eq!(at, "part 42 0 8961 7 0");
        assert_eq!(ids, ["42/11", "42/8000", "42/8001", "42/8950", "42/8960"]);
        let star = Mutation {
            id: "5/3".into(),
            flag: "$seen".into(),
            on: true,
        };
        assert_eq!(imap.write("Other", &star).await, Written::Done);

        let (at, ids) = page(&mut imap, Position::Resume("42 0 8961 7 0"), 5).await;
        assert_eq!(
            (&*at, ids),
            (
                "full 42 0 9002 9 0",
                vec!["42/8970".into(), "42/9001".into()]
            )
        );
    });
    server.join().unwrap();
}

#[derive(Clone, Copy, PartialEq)]
enum Offer {
    Nothing,
    Condstore,
    /// QRESYNC that the server does not confirm, but uses.
    Unconfirmed,
    Qresync,
}

/// With CONDSTORE alone, the highest modseq is that of a message, so a deletion can lower it.
fn modseq(server: &Server, uid: u32) -> u64 {
    let last = server.log.iter().rev().find(|(_, id, _)| *id == uid);
    last.map_or(server.oldest, |(at, ..)| *at) + 1
}

/// One FETCH answer, with its parts in any order. The library rejects every other one, because
/// of a space.
fn fetched(random: &mut Random, uid: u32, seen: bool, subject: Option<String>) -> String {
    let seen = if seen { "\\Seen" } else { "" };
    let space = if random.below(2) == 0 { " " } else { "" };
    let mut parts = vec![format!("UID {uid}"), format!("FLAGS ({seen}{space})")];
    parts.extend(subject.map(|subject| header(&format!("Subject: {subject}\r\n\r\n"))));
    let first = random.below(parts.len() as u64) as usize;
    parts.rotate_left(first);
    format!("* 1 FETCH ({})\r\n", parts.join(" "))
}

/// Serves the inbox and another folder as IMAP text. `None` ends the connection.
fn serve(socket: &TcpStream, folders: &[Arc<Mutex<Server>>; 2], offer: Offer) -> Option<()> {
    // Or every other answer waits 40 ms for the client to confirm the one before.
    socket.set_nodelay(true).ok()?;
    let qresync = offer == Offer::Qresync;
    let vanished = qresync || offer == Offer::Unconfirmed;
    let mut stream: BufReader<Box<dyn Stream>> = BufReader::new(encrypt(socket));
    stream.get_mut().write_all(b"* OK ready\r\n").ok()?;
    let mut epoch = 0;
    let mut server = &folders[0];
    loop {
        let mut line = String::new();
        stream.read_line(&mut line).ok()?;
        let (tag, command) = line.trim_end().split_once(' ')?;
        let words: Vec<_> = command.split([' ', ':', '(', ')']).collect();
        let mut answer = String::new();
        match words[0] {
            "CAPABILITY" => {
                let more = match offer {
                    Offer::Nothing => "",
                    Offer::Condstore => " CONDSTORE",
                    _ => " ENABLE CONDSTORE QRESYNC",
                };
                answer += &format!("* CAPABILITY IMAP4rev1 SASL-IR AUTH=PLAIN{more}\r\n");
            }
            "AUTHENTICATE" => assert_eq!(command, LOGIN),
            "ENABLE" if qresync => answer += "* ENABLED QRESYNC\r\n",
            "ENABLE" => {}
            "LIST" => answer += "* LIST () \"/\" INBOX\r\n* LIST () \"/\" Other\r\n",
            "SELECT" => {
                server = &folders[usize::from(words[1] == "Other")];
                let mut server = server.lock().unwrap();
                if server.busy && server.random.below(25) == 0 {
                    server.forget();
                }
                epoch = server.epoch;
                // A modseq is never zero.
                let modseq = server.state + 1;
                let next = server.next;
                answer += &format!("* {} EXISTS\r\n", server.mail.len());
                answer += &format!("* OK [UIDVALIDITY {epoch}] a\r\n* OK [UIDNEXT {next}] b\r\n");
                let highest = match offer {
                    Offer::Nothing => None,
                    Offer::Qresync => Some(modseq),
                    _ => {
                        assert!(command.ends_with("(CONDSTORE)"), "{command}");
                        let all = server.mail.keys().map(|&uid| self::modseq(&server, uid));
                        Some(all.max().unwrap_or(1))
                    }
                };
                if let Some(highest) = highest {
                    answer += &format!("* OK [HIGHESTMODSEQ {highest}] c\r\n");
                }
                let since = words.iter().position(|word| *word == "QRESYNC");
                if let Some(at) = since.filter(|at| words[at + 2] == epoch.to_string()) {
                    let since: u64 = words[at + 3].parse().unwrap();
                    let changed = server.log.iter().filter(|(at, ..)| at + 1 > since);
                    let mut uids: Vec<u32> = changed.map(|&(_, uid, _)| uid).collect();
                    uids.sort_unstable();
                    uids.dedup();
                    server.seen[2] += u32::from(uids.len() > PAGE);
                    for uid in uids {
                        let seen = server.mail.get(&uid).map(|mail| mail.seen);
                        answer += &match seen {
                            None => format!("* VANISHED (EARLIER) {uid}\r\n"),
                            Some(seen) => fetched(&mut server.random, uid, seen, None),
                        };
                    }
                } else if since.is_some() {
                    server.seen[0] += 1;
                }
            }
            // The UIDs of some messages by their number.
            "FETCH" => {
                assert!(command.ends_with(" UID"), "{command}");
                let server = server.lock().unwrap();
                if server.epoch != epoch {
                    return None;
                }
                for n in words[1].split(',').map(|n| n.parse::<usize>().unwrap()) {
                    if let Some(uid) = server.mail.keys().nth(n - 1) {
                        answer += &format!("* {n} FETCH (UID {uid})\r\n");
                    }
                }
            }
            "UID" if words[1] == "STORE" => {
                let mut server = server.lock().unwrap();
                let uid = words[2].parse().unwrap();
                let on = words[3] == "+FLAGS";
                server.stored.push(on);
                server.mail.get_mut(&uid).unwrap().seen = on;
                server.touch(uid, false);
                // It happened, but Aether does not hear about it.
                if server.random.below(30) == 0 {
                    return None;
                }
                let flags = if on { "\\Seen" } else { "" };
                answer += &format!("* 1 FETCH (UID {uid} FLAGS ({flags}))\r\n");
            }
            "UID" => {
                let first: u32 = words[2].parse().unwrap();
                // One UID is written without a range.
                let last = words[3].parse().unwrap_or(first);
                let since = words.iter().position(|word| *word == "CHANGEDSINCE");
                let since: u64 = since.map_or(0, |at| words[at + 1].parse().unwrap());
                for uid in first..=last {
                    let mut server = server.lock().unwrap();
                    // Others change the mailbox while the answer is on its way.
                    let before = server.state;
                    if server.random.below(4) == 0 {
                        server.race();
                    }
                    if server.epoch != epoch {
                        return None;
                    }
                    if server.busy && server.random.below(40) == 0 {
                        server.seen[1] += 1;
                        let half = answer.len() / 2;
                        stream
                            .get_mut()
                            .write_all(&answer.as_bytes()[..half])
                            .ok()?;
                        return None;
                    }
                    if server.state > before {
                        let &(_, uid, new) = server.log.last().unwrap();
                        let seen = server.mail.get(&uid).map(|mail| mail.seen);
                        answer += &match seen {
                            _ if new => "* 9 EXISTS\r\n".into(),
                            None if vanished => format!("* VANISHED {uid}\r\n"),
                            None => "* 1 EXPUNGE\r\n".into(),
                            Some(seen) => fetched(&mut server.random, uid, seen, None),
                        };
                    }
                    if let Some(message) = server.mail.get(&uid)
                        && modseq(&server, uid) > since
                    {
                        let text = command.contains("SUBJECT");
                        let subject = text.then(|| format!("all k{}", message.key));
                        let seen = message.seen;
                        answer += &fetched(&mut server.random, uid, seen, subject);
                    }
                }
            }
            _ => panic!("{line}"),
        }
        answer += &format!("{tag} OK done\r\n");
        stream.get_mut().write_all(answer.as_bytes()).ok()?;
    }
}

/// At every page of a scan, the user opens a message and changes one in the other folder.
struct Restless {
    imap: Imap,
    db: Db,
    wishes: Arc<Wishes>,
    on: bool,
    interrupted: Arc<AtomicU32>,
}

impl Mailbox for Restless {
    async fn folders(&mut self) -> Result<Vec<String>, Failure> {
        self.imap.folders().await
    }

    async fn page(
        &mut self,
        folder: &str,
        from: Position<'_>,
        limit: usize,
    ) -> Result<Batch, Failure> {
        let page = self.imap.page(folder, from, limit).await?;
        if matches!(page.coverage, Coverage::Part(_)) {
            let (account, on) = (self.db.account, self.on);
            let change = move |store: &mut Store| {
                let inbox = store.bind(account, "INBOX")?;
                let scope = store.bind(account, "Other")?;
                // Not before the first round has come that far.
                let Some(id) = store.search(scope, "all")?.pop() else {
                    return Ok(None);
                };
                let flag = "$seen".into();
                store.set_flag(scope, &Mutation { id, flag, on })?;
                Ok(Some((inbox, store.search(inbox, "all")?.pop())))
            };
            if let Some((inbox, id)) = self.db.ask(change).await.unwrap() {
                self.on = !on;
                self.wishes.change();
                self.interrupted.fetch_add(1, Ordering::SeqCst);
                if let Some(id) = id {
                    self.wishes.open(inbox, id);
                }
            }
        }
        Ok(page)
    }

    async fn write(&mut self, folder: &str, change: &Mutation) -> Written {
        self.imap.write(folder, change).await
    }

    async fn observe(&mut self, folder: &str, id: &str) -> Result<Option<Marks>, Failure> {
        self.imap.observe(folder, id).await
    }

    async fn bodies(
        &mut self,
        folder: &str,
        ids: &[String],
        limit: u32,
    ) -> Result<Vec<(String, Body)>, Failure> {
        self.imap.bodies(folder, ids, limit).await
    }

    fn disconnect(&mut self) {
        self.imap.disconnect();
    }
}

fn converges(offers: [Offer; 2]) {
    let bench = Bench::new();
    let mut seen = [0; 3];
    let interrupted = Arc::new(AtomicU32::new(0));
    for account in 1..=20 {
        // Only Aether changes this one.
        let mut other = Server::new(account);
        other.busy = false;
        other.edit();
        let other = Arc::new(Mutex::new(other));
        let folder = other.clone();
        let connect = |server: Arc<Mutex<Server>>, wishes| {
            server.lock().unwrap().random = Random(account ^ 0xaaaa);
            let offer = offers[account as usize % 2];
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            // Ends with the process.
            thread::spawn(move || {
                let folders = [server, folder];
                for socket in listener.incoming() {
                    serve(&socket.unwrap(), &folders, offer);
                }
            });
            let mut imap = imap("localhost", port);
            // Ten minutes would never pass here.
            imap.compare_every = Duration::ZERO;
            Restless {
                imap,
                db: bench.db(account),
                wishes,
                on: true,
                interrupted: interrupted.clone(),
            }
        };
        converge(&bench, account, '/', &mut seen, connect);
        // Each change once, and in the order in which they were made.
        let other = other.lock().unwrap();
        let expected = (0..other.stored.len()).map(|n| n % 2 == 0);
        assert!(other.stored.iter().copied().eq(expected), "{account}");
        let left = move |store: &mut Store| {
            let scope = store.bind(account, "Other")?;
            Ok((
                store.outstanding(scope)?.is_none(),
                store.refused(scope)?.len(),
            ))
        };
        assert_eq!(run(bench.db(account).ask(left)), Ok((true, 0)), "{account}");
    }
    let interrupted = interrupted.load(Ordering::SeqCst);
    println!("expired, lost, split: {seen:?}, interrupted: {interrupted}");
    assert!(seen[1] > 30 && interrupted > 100, "{seen:?} {interrupted}");
    let reports = offers[0] == Offer::Qresync;
    assert!(!reports || seen[0] > 10 && seen[2] > 10, "{seen:?}");
}

#[test]
fn qresync_converges_on_the_server_after_random_faults() {
    converges([Offer::Qresync; 2]);
}

#[test]
fn comparing_uids_converges_on_the_server_after_random_faults() {
    converges([Offer::Nothing; 2]);
}

/// The daily comparison never comes, so the modseq and the number have to be enough.
#[test]
fn condstore_converges_on_the_server_after_random_faults() {
    converges([Offer::Condstore, Offer::Unconfirmed]);
}

/// A connection that has listed `folders`, to a server with MOVE.
fn with_folders(folders: &str) -> Script {
    let mut script = hello(false);
    script.pop();
    let offer = "* CAPABILITY IMAP4rev1 MOVE UIDPLUS\r\nTAG OK done\r\n";
    script.push(("CAPABILITY", offer.into()));
    script.push(("LIST \"\" *", format!("{folders}TAG OK done\r\n")));
    script
}

fn moving(id: &str, to: Goal) -> Move {
    Move { id: id.into(), to }
}

const MOVED: &str = "* OK [COPYUID 5 7 1] moved\r\n* 3 EXPUNGE\r\nTAG OK done\r\n";

#[test]
fn a_message_goes_to_the_folder_that_the_server_marks_or_that_has_the_name() {
    use Goal::{Archive, Trash};
    const ONLY: &str = "* LIST () \"/\" INBOX\r\n";
    let refused = || Written::Refused(Refusal::Unsupported);
    // The other folders, where to, what the client sends besides opening the inbox, the answer.
    type Case = (
        &'static str,
        Goal,
        &'static [(&'static str, &'static str)],
        Written,
    );
    let cases: [Case; 9] = [
        // As at iCloud.
        (
            "* LIST (\\HasNoChildren \\Trash) \"/\" \"Deleted Messages\"\r\n* LIST () \"/\" Trash\r\n",
            Trash,
            &[("UID MOVE 7 \"Deleted Messages\"", MOVED)],
            Written::Done,
        ),
        (
            "* LIST () \"/\" Archive\r\n* LIST () \"/\" Work/Archives\r\n",
            Archive,
            &[("UID MOVE 7 Archive", MOVED)],
            Written::Done,
        ),
        // On this server every folder is inside the inbox.
        (
            "* LIST () \".\" INBOX.Trash\r\n",
            Trash,
            &[("UID MOVE 7 INBOX.Trash", MOVED)],
            Written::Done,
        ),
        (
            "* LIST () \".\" INBOX.Trash\r\n",
            Archive,
            &[
                ("CREATE INBOX.Archive", "TAG OK done\r\n"),
                ("SUBSCRIBE INBOX.Archive", "TAG NO never\r\n"),
                ("UID MOVE 7 INBOX.Archive", MOVED),
            ],
            Written::Done,
        ),
        (
            "",
            Archive,
            &[
                ("CREATE Archive", "TAG NO [ALREADYEXISTS] there\r\n"),
                ("SUBSCRIBE Archive", "TAG OK done\r\n"),
                ("UID MOVE 7 Archive", MOVED),
            ],
            Written::Done,
        ),
        (
            "",
            Archive,
            &[("CREATE Archive", "TAG NO no\r\n")],
            refused(),
        ),
        // Nothing was sent, so it is tried again later.
        (
            "",
            Archive,
            &[("CREATE Archive", "")],
            Written::NotSent(Failure::Interrupted),
        ),
        ("* LIST () \"/\" Bin\r\n", Trash, &[], refused()),
        (
            "* LIST (\\Trash) \"/\" A\r\n* LIST (\\Trash) \"/\" B\r\n",
            Trash,
            &[],
            refused(),
        ),
    ];
    for (n, (others, to, commands, expected)) in cases.into_iter().enumerate() {
        let inbox = match others.contains("\".\"") {
            true => "* LIST () \".\" INBOX\r\n",
            false => ONLY,
        };
        let mut script = with_folders(&format!("{inbox}{others}"));
        for (command, answer) in commands {
            if command.starts_with("UID") {
                script.push((SELECT, selected(42, 10, None, "")));
            }
            script.push((command, (*answer).into()));
        }
        if !matches!(expected, Written::NotSent(_)) {
            script.push((END, String::new()));
        }
        let (mut imap, server) = peer(vec![script]);
        run(async {
            imap.folders().await.unwrap();
            let written = imap.relocate("INBOX", &moving("42/7", to)).await;
            assert_eq!(written, expected, "{n}");
        });
        drop(imap);
        server.join().unwrap();
    }
}

#[test]
fn a_message_goes_back_to_the_inbox() {
    let list = "* LIST () \"/\" INBOX\r\n* LIST (\\Trash) \"/\" Bin\r\n\
        * LIST (\\Archive) \"/\" Kept\r\n";
    for (folder, select) in [("Bin", "SELECT Bin"), ("Kept", "SELECT Kept")] {
        let mut script = with_folders(list);
        script.extend([
            (select, selected(5, 10, None, "")),
            // Or another program could remove it there.
            (UNMARK, "TAG OK done\r\n".into()),
            ("UID MOVE 7 INBOX", MOVED.into()),
            (END, String::new()),
        ]);
        let (mut imap, server) = peer(vec![script]);
        run(async {
            imap.folders().await.unwrap();
            let written = imap.relocate(folder, &moving("5/7", Goal::Inbox)).await;
            assert_eq!(written, Written::Done);
        });
        drop(imap);
        server.join().unwrap();
    }
}

const MARK: &str = "UID STORE 7 +FLAGS.SILENT (\\Deleted)";
const UNMARK: &str = "UID STORE 7 -FLAGS.SILENT (\\Deleted)";

#[test]
fn only_what_is_in_the_trash_is_removed_and_nothing_else_with_it() {
    const LOOK: &str = "UID FETCH 7 (UID FLAGS)";
    const OK: &str = "TAG OK done\r\n";
    const REMOVE: (&str, &str) = ("UID EXPUNGE 7", "* 1 EXPUNGE\r\nTAG OK done\r\n");
    let forbidden = || Written::Refused(Refusal::Forbidden);
    let lost = || Written::NotSent(Failure::Interrupted);
    // Where it is, what the client sends there, and the outcome.
    type Case = (
        &'static str,
        &'static [(&'static str, &'static str)],
        Written,
    );
    let cases: [Case; 7] = [
        ("Bin", &[(MARK, OK), REMOVE, (LOOK, OK)], Written::Done),
        (
            "Bin",
            &[
                (MARK, OK),
                ("UID EXPUNGE 7", OK),
                (
                    LOOK,
                    "* 1 FETCH (UID 7 FLAGS (\\Deleted))\r\nTAG OK done\r\n",
                ),
            ],
            Written::Unknown,
        ),
        // The mark must not stay, or another program would remove it.
        (
            "Bin",
            &[
                (MARK, OK),
                ("UID EXPUNGE 7", "TAG NO never\r\n"),
                (UNMARK, OK),
            ],
            forbidden(),
        ),
        ("Bin", &[(MARK, "TAG NO never\r\n")], forbidden()),
        // Marking removes nothing, so it can be done again.
        ("Bin", &[(MARK, "")], lost()),
        (
            "Bin",
            &[(MARK, OK), ("UID EXPUNGE 7", "")],
            Written::Unknown,
        ),
        ("INBOX", &[], Written::Refused(Refusal::Unsupported)),
    ];
    let list = "* LIST () \"/\" INBOX\r\n* LIST (\\Trash) \"/\" Bin\r\n";
    for (n, (folder, commands, expected)) in cases.into_iter().enumerate() {
        let mut script = with_folders(list);
        if !commands.is_empty() {
            script.push(("SELECT Bin", selected(42, 10, None, "")));
        }
        let ends = commands.last().is_some_and(|(_, answer)| answer.is_empty());
        script.extend(
            commands
                .iter()
                .map(|(c, answer)| (*c, (*answer).to_owned())),
        );
        if !ends {
            script.push((END, String::new()));
        }
        let (mut imap, server) = peer(vec![script]);
        run(async {
            imap.folders().await.unwrap();
            let written = imap.relocate(folder, &moving("42/7", Goal::Nowhere)).await;
            assert_eq!(written, expected, "{n}");
        });
        drop(imap);
        server.join().unwrap();
    }

    // A server that can only remove everything that is marked.
    let mut script = with_folders(list);
    // The second list counts, after the login.
    let mut offers = script.iter_mut();
    let offer = offers.rfind(|(command, _)| *command == "CAPABILITY");
    offer.unwrap().1 = "* CAPABILITY IMAP4rev1 MOVE\r\nTAG OK done\r\n".into();
    script.push((END, String::new()));
    let (mut imap, server) = peer(vec![script]);
    run(async {
        imap.folders().await.unwrap();
        let written = imap.relocate("Bin", &moving("42/7", Goal::Nowhere)).await;
        assert_eq!(written, Written::Refused(Refusal::Unsupported));
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn folder_names_are_readable() {
    let names = [
        ("Entw&APw-rfe", "Entwürfe"),
        ("Tom &- Jerry", "Tom & Jerry"),
        // From RFC 3501.
        ("~peter/mail/&U,BTFw-/&ZeVnLIqe-", "~peter/mail/台北/日本語"),
        ("&2D3cSw-", "👋"),
        // A server that does not follow the rule.
        ("Größe", "Größe"),
        ("R&D", "R&D"),
        ("R&D-Team", "R&D-Team"),
        ("&2D0-", "&2D0-"),
        ("&AP-x&AOQ-", "&AP-xä"),
    ];
    let list: String = names
        .iter()
        .map(|(name, _)| format!("* LIST () \"/\" {{{}}}\r\n{name}\r\n", name.len()))
        .collect();
    let mut script = with_folders(&list);
    script.push((END, String::new()));
    let (mut imap, server) = peer(vec![script]);
    run(async {
        let folders = imap.folders().await.unwrap();
        for (name, expected) in names {
            // The adapter keeps using the server's name.
            assert!(folders.iter().any(|folder| folder == name), "{name}");
            let places = imap.mailboxes(name).await.unwrap();
            assert_eq!(places[0].name, expected);
        }
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn a_new_archive_is_made_once_and_mailboxes_have_their_roles() {
    let list = "* LIST () \"/\" INBOX\r\n* LIST (\\Sent) \"/\" Out\r\n";
    let mut script = with_folders(list);
    script.extend([
        ("CREATE Archive", "TAG OK done\r\n".to_owned()),
        ("SUBSCRIBE Archive", "TAG OK done\r\n".into()),
        (SELECT, selected(42, 10, None, "")),
        ("UID MOVE 7 Archive", MOVED.into()),
        // Without a copy it is not certain.
        ("UID MOVE 8 Archive", "TAG OK done\r\n".into()),
        (END, String::new()),
    ]);
    let (mut imap, server) = peer(vec![script]);
    run(async {
        imap.folders().await.unwrap();
        for (folder, role) in [("INBOX", "inbox"), ("Out", "sent")] {
            let place = Place {
                remote: String::new(),
                name: folder.into(),
                role: Some(role.into()),
            };
            assert_eq!(imap.mailboxes(folder).await.unwrap(), [place]);
        }
        for (id, expected) in [("42/7", Written::Done), ("42/8", Written::Unknown)] {
            let written = imap.relocate("INBOX", &moving(id, Goal::Archive)).await;
            assert_eq!(written, expected);
        }
        // It would only get another number.
        let same = imap
            .relocate("Archive", &moving("1/1", Goal::Archive))
            .await;
        assert_eq!(same, Written::Refused(Refusal::Unsupported));
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn only_a_copy_of_this_message_settles_a_move() {
    use Refusal::{Forbidden, Invalid, Unsupported};
    const TRASH: &str = "* LIST () \"/\" INBOX\r\n* LIST (\\Trash) \"/\" T\r\n";
    for (answer, expected) in [
        ("TAG OK [COPYUID 5 9:5 1:5] done\r\n", Written::Done),
        (
            "* OK [COPYUID 5 1,7 1:2] a\r\nTAG OK done\r\n",
            Written::Done,
        ),
        // It was gone, or the server says nothing about copies.
        ("TAG OK done\r\n", Written::Unknown),
        ("* 3 EXPUNGE\r\nTAG OK done\r\n", Written::Unknown),
        ("TAG OK [COPYUID 5 8 1] done\r\n", Written::Unknown),
        // It can have happened all the same.
        ("* OK [COPYUID 5 7 1] a\r\nTAG NO no\r\n", Written::Unknown),
        ("TAG NO [EXPUNGEISSUED] gone\r\n", Written::Unknown),
        ("TAG NO [TRYCREATE] none\r\n", Written::Refused(Unsupported)),
        ("TAG NO [OVERQUOTA] full\r\n", Written::Refused(Unsupported)),
        ("TAG NO [NOPERM] no\r\n", Written::Refused(Forbidden)),
        ("TAG BAD no\r\n", Written::Refused(Invalid)),
        ("", Written::Unknown),
    ] {
        let mut script = with_folders(TRASH);
        script.push((SELECT, selected(42, 10, None, "")));
        script.push(("UID MOVE 7 T", answer.into()));
        let (mut imap, server) = peer(vec![script]);
        run(async {
            imap.folders().await.unwrap();
            let written = imap.relocate("INBOX", &moving("42/7", Goal::Trash)).await;
            assert_eq!(written, expected, "{answer}");
        });
        server.join().unwrap();
    }
    // Another epoch, a folder that may only be read, and a server without MOVE.
    let read_only = selected(42, 10, None, "").replace("READ-WRITE", "READ-ONLY");
    for (opened, expected) in [
        (
            Some(selected(43, 10, None, "")),
            Written::NotSent(Failure::Expired),
        ),
        (Some(read_only), Written::Refused(Forbidden)),
        (None, Written::Refused(Unsupported)),
    ] {
        let mut script = with_folders(TRASH);
        match opened {
            Some(opened) => script.push((SELECT, opened)),
            None => {
                let offer = script
                    .iter_mut()
                    .rev()
                    .find(|(sent, _)| *sent == "CAPABILITY");
                let (_, offer) = offer.unwrap();
                *offer = offer.replace(" MOVE", "");
            }
        }
        script.push((END, String::new()));
        let (mut imap, server) = peer(vec![script]);
        run(async {
            imap.folders().await.unwrap();
            let written = imap.relocate("INBOX", &moving("42/7", Goal::Trash)).await;
            assert_eq!(written, expected);
        });
        drop(imap);
        server.join().unwrap();
    }
}
