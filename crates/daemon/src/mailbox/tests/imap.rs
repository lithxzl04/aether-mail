//! The IMAP adapter against scripted TLS connections on loopback, and against a server that
//! speaks real IMAP text while others change its mailbox.
use super::{Bench, PAGE, Random, Server, converge, run};
use crate::{
    mailbox::{
        Batch, Coverage, Failure, Item, Mailbox, Mutation, Position, Refusal, Written, imap::Imap,
    },
    tls::{
        CONNECT_LIMIT,
        tests::{Stream, encrypt, trusting},
    },
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

/// Commands without their tag, and the answers. `TAG` stands for the tag. A line that has none
/// belongs to the command before it. After `END` the client must not send anything.
pub(super) type Script = Vec<(&'static str, String)>;

pub(super) const END: &str = "END";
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
fn peer(scripts: Vec<Script>) -> (Imap, JoinHandle<()>) {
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
                if expected == END {
                    let mut rest = Vec::new();
                    // Dropping the client ends the connection without a TLS goodbye.
                    let _ = stream.read_to_end(&mut rest);
                    assert_eq!(String::from_utf8_lossy(&rest), "");
                } else if !expected.is_empty() {
                    let mut line = String::new();
                    stream.read_line(&mut line).unwrap();
                    let line = line.trim_end();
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

pub(super) fn selected(epoch: u32, next: u32, modseq: Option<u32>, report: &str) -> String {
    let modseq = modseq.map_or("NOMODSEQ".into(), |n| format!("HIGHESTMODSEQ {n}"));
    format!(
        "* 3 EXISTS\r\n* OK [UIDVALIDITY {epoch}] a\r\n* OK [UIDNEXT {next}] b\r\n\
        * OK [{modseq}] c\r\n{report}TAG OK [READ-WRITE] done\r\n"
    )
}

pub(super) fn mail(uid: u32, flags: &str, subject: &str) -> String {
    format!(
        "* 1 FETCH (UID {uid} FLAGS ({flags}) \
        ENVELOPE (NIL {subject} NIL NIL NIL NIL NIL NIL NIL NIL))\r\n"
    )
}

/// The coverage and the changes as text.
fn shown(page: Result<Batch, Failure>) -> Result<(String, Vec<String>), Failure> {
    let Batch { coverage, changes } = page?;
    let coverage = match coverage {
        Coverage::Part(token) => format!("part {token}"),
        Coverage::Full(cursor) => format!("full {cursor}"),
        Coverage::Delta { cursor, more } => format!("delta {cursor} {more}"),
    };
    let change = |(id, item)| match item {
        Item::Put(text, marks) => format!("{id} put {text} {:?}", marks.flags),
        Item::Mark(marks) => format!("{id} mark {:?}", marks.flags),
        Item::Gone => format!("{id} gone"),
    };
    Ok((coverage, changes.into_iter().map(change).collect()))
}

pub(super) const SELECT: &str = "SELECT INBOX";
const SINCE_9: &str = "SELECT INBOX (QRESYNC (42 9))";

#[test]
fn a_scan_resumes_after_its_last_uid_and_keeps_its_first_modseq() {
    let mut first = hello(true);
    first.push((SELECT, selected(42, 100, Some(9), "")));
    let page = [
        mail(3, "\\Seen \\Recent $Work", "{5}\r\nhello"),
        // A change made meanwhile. It has no subject, and the first delta reports it.
        "* 1 FETCH (UID 3 FLAGS () MODSEQ (10))\r\n".into(),
        mail(70, "$seen", "NIL"),
        mail(80, "", "\"cut off\""),
    ];
    first.push(("UID FETCH 1:99 (UID FLAGS ENVELOPE)", page.concat()));
    let mut second = hello(true);
    second.push((SELECT, selected(42, 101, Some(12), "")));
    second.push((
        "UID FETCH 71:100 (UID FLAGS ENVELOPE)",
        mail(100, "", "\"new\"") + "TAG OK done\r\n",
    ));
    let (mut imap, server) = peer(vec![first, second]);
    run(async {
        let page = shown(imap.page("INBOX", Position::Start, 2).await).unwrap();
        assert_eq!(page.0, "part 42 9 71 0");
        // A keyword that looks like a system flag is not taken for one.
        let first = r#"42/3 put hello {"$seen", "$work"}"#;
        assert_eq!(page.1, [first, "42/70 put  {}"]);
        // The third message was read but not returned, and then the connection ended.
        let from = Position::Resume("42 9 71 0");
        assert!(imap.page("INBOX", from, 2).await.is_err());
        imap.disconnect();
        let page = shown(imap.page("INBOX", from, 2).await).unwrap();
        assert_eq!(page.0, "full 42 9 101 0");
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
        "UID FETCH 10:20 (UID FLAGS ENVELOPE)",
        mail(20, "", "\"new\"") + "TAG OK done\r\n",
    ));
    whole.push((
        "SELECT INBOX (QRESYNC (42 12))",
        selected(42, 21, Some(12), ""),
    ));
    let (mut imap, server) = peer(vec![lost, whole]);
    run(async {
        let old = "42 9 10 0";
        let from = Position::Since(old);
        let page = shown(imap.page("INBOX", from, PAGE).await);
        assert_eq!(page, Err(Failure::Interrupted));
        imap.disconnect();
        let page = shown(imap.page("INBOX", from, PAGE).await).unwrap();
        assert_eq!(page.0, format!("delta {old} true"));
        assert_eq!(page.1, ["42/3 gone", "42/5 gone", "42/6 gone"]);
        let page = shown(imap.page("INBOX", from, PAGE).await).unwrap();
        assert_eq!(page.0, "delta 42 12 10 0 true");
        assert_eq!(page.1, [r#"42/7 mark {"$seen"}"#]);
        let from = Position::Since("42 12 10 0");
        let page = shown(imap.page("INBOX", from, PAGE).await).unwrap();
        assert_eq!(page.0, "delta 42 12 21 0 false");
        assert_eq!(page.1, ["42/20 put new {}"]);
        // Nothing new: the same cursor and no changes.
        let from = Position::Since("42 12 21 0");
        let page = shown(imap.page("INBOX", from, PAGE).await).unwrap();
        assert_eq!(page, ("delta 42 12 21 0 false".into(), vec![]));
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
        let page = run(imap.page("INBOX", Position::Since("42 9 10 0"), PAGE));
        assert_eq!(shown(page), Err(failure), "{case}");
        drop(imap);
        // The oversized answer may meet a closed socket.
        assert!(server.join().is_ok() || case.contains("xxx"), "{case}");
    }
    let (mut imap, _server) = peer(vec![]);
    for token in ["", "1 2 3", "0 1 1 0", "1 1 0 0", "1 1 1 0 0", "a 1 1 0"] {
        let page = run(imap.page("INBOX", Position::Since(token), PAGE));
        assert_eq!(shown(page), Err(Expired), "{token}");
    }
}

#[test]
fn without_qresync_any_change_to_an_old_message_expires_the_cursor() {
    const FLAGS: &str = "UID FETCH 1:9 (UID FLAGS)";
    let list = |uids: &[(u32, &str)]| {
        let line =
            |(uid, flags): &(u32, &str)| format!("* 1 FETCH (UID {uid} FLAGS ({flags}))\r\n");
        uids.iter().map(line).collect::<String>() + "TAG OK done\r\n"
    };
    let same = list(&[(4, "\\Seen"), (8, "")]);
    let mut script = hello(false);
    let folder = |next| (SELECT, selected(42, next, None, ""));
    script.extend([
        folder(10),
        (
            "UID FETCH 1:9 (UID FLAGS ENVELOPE)",
            mail(4, "\\Seen", "\"a\"") + &mail(8, "", "\"b\"") + "TAG OK done\r\n",
        ),
        folder(10),
        (FLAGS, same.clone()),
        // A new message leaves the old ones as they were.
        folder(12),
        // An EXPUNGE names a position, never a UID.
        (FLAGS, format!("* 2 EXPUNGE\r\n{same}")),
        (
            "UID FETCH 10:11 (UID FLAGS ENVELOPE)",
            mail(11, "", "\"c\"") + "TAG OK done\r\n",
        ),
    ]);
    for changed in [
        list(&[(4, ""), (8, "")]),
        list(&[(8, "")]),
        list(&[(4, "\\Seen"), (8, ""), (4, "")]),
    ] {
        script.extend([folder(10), (FLAGS, changed)]);
    }
    let (mut imap, server) = peer(vec![script]);
    run(async {
        let page = shown(imap.page("INBOX", Position::Start, PAGE).await).unwrap();
        assert_eq!(page.1, [r#"42/4 put a {"$seen"}"#, "42/8 put b {}"]);
        let cursor = page.0.strip_prefix("full ").unwrap().to_owned();
        let from = Position::Since(&cursor);
        let page = shown(imap.page("INBOX", from, PAGE).await).unwrap();
        assert_eq!(page, (format!("delta {cursor} false"), vec![]));
        let page = shown(imap.page("INBOX", from, PAGE).await).unwrap();
        assert!(page.0.starts_with("delta 42 0 12 "), "{}", page.0);
        assert_eq!(page.1, ["42/11 put c {}"]);
        for _ in 0..3 {
            let page = imap.page("INBOX", from, PAGE).await;
            assert_eq!(shown(page), Err(Failure::Expired));
        }
    });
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
    const LIST: &str = "LIST \"\" *";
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

/// Serves the shared mailbox as IMAP text. `None` ends the connection.
fn serve(socket: &TcpStream, server: &Mutex<Server>, qresync: bool) -> Option<()> {
    let mut stream: BufReader<Box<dyn Stream>> = BufReader::new(encrypt(socket));
    stream.get_mut().write_all(b"* OK ready\r\n").ok()?;
    let mut epoch = 0;
    loop {
        let mut line = String::new();
        stream.read_line(&mut line).ok()?;
        let (tag, command) = line.trim_end().split_once(' ')?;
        let words: Vec<_> = command.split([' ', ':', '(', ')']).collect();
        let mut answer = String::new();
        match words[0] {
            "CAPABILITY" => {
                let more = if qresync { " ENABLE QRESYNC" } else { "" };
                answer += &format!("* CAPABILITY IMAP4rev1 SASL-IR AUTH=PLAIN{more}\r\n");
            }
            "AUTHENTICATE" => assert_eq!(command, LOGIN),
            "ENABLE" => answer += "* ENABLED QRESYNC\r\n",
            "LIST" => answer += "* LIST () \"/\" INBOX\r\n",
            "SELECT" => {
                let mut server = server.lock().unwrap();
                if server.busy && server.random.below(25) == 0 {
                    server.forget();
                }
                epoch = server.epoch;
                // A modseq is never zero.
                let modseq = server.state + 1;
                let next = server.next;
                answer += &format!("* OK [UIDVALIDITY {epoch}] a\r\n* OK [UIDNEXT {next}] b\r\n");
                if qresync {
                    answer += &format!("* OK [HIGHESTMODSEQ {modseq}] c\r\n");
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
                        answer += &match server.mail.get(&uid) {
                            None => format!("* VANISHED (EARLIER) {uid}\r\n"),
                            Some(mail) => {
                                let seen = if mail.seen { "\\Seen" } else { "" };
                                format!("* 1 FETCH (UID {uid} FLAGS ({seen}))\r\n")
                            }
                        };
                    }
                } else if since.is_some() {
                    server.seen[0] += 1;
                }
            }
            "UID" => {
                let first: u32 = words[2].parse().unwrap();
                // One UID is written without a range.
                let last = words[3].parse().unwrap_or(first);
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
                        answer += &match server.mail.get(&uid) {
                            _ if new => "* 9 EXISTS\r\n".into(),
                            None if qresync => format!("* VANISHED {uid}\r\n"),
                            None => "* 1 EXPUNGE\r\n".into(),
                            Some(mail) => {
                                let seen = if mail.seen { "\\Seen" } else { "" };
                                format!("* 1 FETCH (UID {uid} FLAGS ({seen}))\r\n")
                            }
                        };
                    }
                    if let Some(message) = server.mail.get(&uid) {
                        let seen = if message.seen { "\\Seen" } else { "" };
                        if command.contains("ENVELOPE") {
                            answer += &mail(uid, seen, &format!("\"all k{}\"", message.key));
                        } else {
                            answer += &format!("* 1 FETCH (UID {uid} FLAGS ({seen}))\r\n");
                        }
                    }
                }
            }
            _ => panic!("{line}"),
        }
        answer += &format!("{tag} OK done\r\n");
        stream.get_mut().write_all(answer.as_bytes()).ok()?;
    }
}

fn converges(qresync: bool) {
    let bench = Bench::new();
    let mut seen = [0; 3];
    for account in 1..=20 {
        converge(
            &bench,
            account,
            '/',
            &mut seen,
            |server: Arc<Mutex<Server>>| {
                server.lock().unwrap().random = Random(account ^ 0xaaaa);
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                let port = listener.local_addr().unwrap().port();
                // Ends with the process.
                thread::spawn(move || {
                    for socket in listener.incoming() {
                        serve(&socket.unwrap(), &server, qresync);
                    }
                });
                imap("localhost", port)
            },
        );
    }
    println!("expired, lost, split: {seen:?}");
    assert!(seen[1] > 30, "{seen:?}");
    assert!(!qresync || seen[0] > 10 && seen[2] > 10, "{seen:?}");
}

#[test]
fn qresync_converges_on_the_server_after_random_faults() {
    converges(true);
}

#[test]
fn comparing_uids_converges_on_the_server_after_random_faults() {
    converges(false);
}
