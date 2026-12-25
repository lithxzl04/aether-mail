//! IDLE of the IMAP adapter against scripted TLS connections (ADR-0027).
use super::{
    PAGE,
    imap::{END, LIST, SELECT, Script, hello, peer, selected},
    run,
};
use crate::{
    mailbox::{Failure, Mailbox, Position, imap::Imap},
    tls::CONNECT_LIMIT,
};
use std::{
    future::{pending, ready},
    pin::pin,
    time::{Duration, Instant},
};
use tokio::time::{sleep, timeout};

const IDLE: &str = "IDLE";
const DONE: &str = "DONE";
/// What the fixture's inbox has: UIDs up to 9, three messages.
const NEXT: u32 = 10;

fn text(answer: &str) -> String {
    answer.to_owned()
}

/// A connection that has read the inbox, to a server with or without IDLE.
fn read(idles: bool) -> Script {
    let mut script = hello(false);
    if idles {
        script.pop();
        let offer = "* CAPABILITY IMAP4rev1 IDLE\r\nTAG OK done\r\n";
        script.push(("CAPABILITY", offer.into()));
    }
    script.push((LIST, "* LIST () \"/\" INBOX\r\nTAG OK done\r\n".into()));
    script.push((SELECT, selected(42, NEXT, None, "")));
    script
}

/// Reads the inbox up to its last message, as a round does.
async fn look(imap: &mut Imap) {
    assert_eq!(imap.folders().await.unwrap(), ["INBOX"]);
    let cursor = format!("42 0 {NEXT} 3 {}", crate::outbox::since_1970().as_secs());
    let page = imap.page("INBOX", Position::Since(&cursor), PAGE).await;
    assert!(page.unwrap().changes.is_empty());
}

/// The inbox, if something is new there. A limit shows a hint that never comes.
async fn listen(imap: &mut Imap) -> Result<Option<String>, Failure> {
    let never = pin!(pending());
    let heard = timeout(Duration::from_secs(8), imap.listen(never)).await;
    heard.expect("it heard nothing")
}

/// The same, but the user wants something after a moment.
async fn interrupted(imap: &mut Imap) -> Result<Option<String>, Failure> {
    let user = pin!(sleep(Duration::from_millis(100)));
    imap.listen(user).await
}

fn news() -> Result<Option<String>, Failure> {
    Ok(Some("INBOX".into()))
}

const LISTED: &str = "* LIST () \"/\" INBOX\r\nTAG OK done\r\n";

#[test]
fn every_change_in_the_inbox_is_a_hint() {
    let reports = [
        "* 4 EXISTS\r\n",
        "* 2 EXPUNGE\r\n",
        "* VANISHED 7\r\n",
        "* 1 FETCH (FLAGS (\\Seen))\r\n",
        "* OK Still here\r\n* 0 RECENT\r\n* 3 EXISTS\r\n* 4 EXISTS\r\n",
    ];
    for report in reports {
        // With the server's "+", a moment later, and after the user wanted something else.
        for place in 0..3 {
            let mut script = read(true);
            script.push((SELECT, selected(42, NEXT, None, "")));
            let end = "TAG OK done\r\n";
            match place {
                0 => {
                    script.push((IDLE, format!("+ idling\r\n{report}")));
                    script.push((DONE, end.into()));
                }
                1 => {
                    script.push((IDLE, text("+ idling\r\n")));
                    script.push(("", report.into()));
                    script.push((DONE, end.into()));
                }
                _ => {
                    script.push((IDLE, text("+ idling\r\n")));
                    script.push((DONE, format!("{report}{end}")));
                }
            }
            // The connection is as good as before.
            script.extend([(LIST, LISTED.to_owned()), (END, String::new())]);
            let (mut imap, server) = peer(vec![script]);
            run(async {
                look(&mut imap).await;
                let heard = match place {
                    2 => interrupted(&mut imap).await,
                    _ => listen(&mut imap).await,
                };
                assert_eq!(heard, news(), "{report} {place}");
                assert!(imap.folders().await.is_ok());
            });
            drop(imap);
            assert!(server.join().is_ok(), "{report} {place}");
        }
    }
}

#[test]
fn what_came_between_the_look_and_idle_is_not_missed() {
    // A new message, one less, a changed flag at a server with CONDSTORE, and another inbox.
    let removed = selected(42, NEXT, None, "").replace("* 3 EXISTS", "* 2 EXISTS");
    let cases = [
        selected(42, NEXT + 1, None, ""),
        removed,
        selected(43, NEXT, None, ""),
    ];
    for opened in cases {
        let mut script = read(true);
        // IDLE is not needed for it.
        script.extend([(SELECT, opened.clone()), (END, String::new())]);
        let (mut imap, server) = peer(vec![script]);
        run(async {
            look(&mut imap).await;
            assert_eq!(listen(&mut imap).await, news());
        });
        drop(imap);
        assert!(server.join().is_ok(), "{opened}");
    }
}

#[test]
fn signs_of_life_and_odd_lines_are_no_hint() {
    let mut script = read(true);
    let noise = "* OK Still here\r\n* 3 EXISTS\r\n* 0 RECENT\r\n* FLAGS (a)\r\n\
        * 1 FETCH (FLAGS (\\Seen ))\r\n* CAPABILITY IMAP4rev1\r\n";
    for _ in 0..2 {
        script.extend([
            (SELECT, selected(42, NEXT, None, "")),
            (IDLE, format!("{noise}+ idling\r\n{noise}")),
            (DONE, format!("{noise}TAG OK done\r\n")),
        ]);
    }
    script.push((END, String::new()));
    let (mut imap, server) = peer(vec![script]);
    run(async {
        look(&mut imap).await;
        for _ in 0..2 {
            assert_eq!(interrupted(&mut imap).await, Ok(None));
        }
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn a_user_who_is_quicker_than_the_server_still_ends_idle_cleanly() {
    let mut script = read(true);
    script.extend([
        (SELECT, selected(42, NEXT, None, "")),
        (IDLE, text("+ idling\r\n")),
        (DONE, text("TAG OK done\r\n")),
        (LIST, LISTED.to_owned()),
        (END, String::new()),
    ]);
    let (mut imap, server) = peer(vec![script]);
    run(async {
        look(&mut imap).await;
        assert_eq!(imap.listen(pin!(ready(()))).await, Ok(None));
        assert!(imap.folders().await.is_ok());
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn without_idle_the_server_is_left_alone() {
    // Not offered, refused in both ways, and ended by the server itself.
    let refusals = [
        None,
        Some("TAG NO not now\r\n"),
        Some("TAG BAD what\r\n"),
        Some("+ idling\r\nTAG OK that is enough\r\n"),
    ];
    for refusal in refusals {
        let mut script = read(refusal.is_some());
        if let Some(refusal) = refusal {
            script.push((SELECT, selected(42, NEXT, None, "")));
            script.push((IDLE, refusal.into()));
        }
        script.extend([(LIST, LISTED.to_owned()), (END, String::new())]);
        let (mut imap, server) = peer(vec![script]);
        run(async {
            look(&mut imap).await;
            for _ in 0..2 {
                assert_eq!(interrupted(&mut imap).await, Ok(None), "{refusal:?}");
            }
            assert!(imap.folders().await.is_ok());
        });
        drop(imap);
        assert!(server.join().is_ok(), "{refusal:?}");
    }

    // Before the inbox was read there is nothing to compare with.
    let mut script = read(true);
    script.pop();
    script.push((END, String::new()));
    let (mut imap, server) = peer(vec![script]);
    run(async {
        assert_eq!(interrupted(&mut imap).await, Ok(None));
        assert!(imap.folders().await.is_ok());
        assert_eq!(interrupted(&mut imap).await, Ok(None));
    });
    drop(imap);
    server.join().unwrap();
}

#[test]
fn a_connection_that_died_during_idle_is_noticed() {
    let silent = String::new;
    let open = || (SELECT, selected(42, NEXT, None, ""));
    // The server never accepts, never ends, hangs up while the user reads, and says so first.
    let cases: [(Script, bool, Duration); 4] = [
        (
            vec![open(), (IDLE, silent()), (END, silent())],
            false,
            CONNECT_LIMIT,
        ),
        (
            vec![
                open(),
                (IDLE, text("+ idling\r\n")),
                (DONE, silent()),
                (END, silent()),
            ],
            true,
            Duration::from_secs(1),
        ),
        (
            vec![open(), (IDLE, text("+ idling\r\n"))],
            false,
            Duration::ZERO,
        ),
        (
            vec![
                open(),
                (IDLE, text("+ idling\r\n* BYE too long\r\n")),
                (END, silent()),
            ],
            false,
            Duration::ZERO,
        ),
    ];
    for (i, (rest, user, least)) in cases.into_iter().enumerate() {
        let mut script = read(true);
        script.extend(rest);
        let (mut imap, server) = peer(vec![script]);
        run(async {
            look(&mut imap).await;
            let start = Instant::now();
            let heard = match user {
                true => interrupted(&mut imap).await,
                false => listen(&mut imap).await,
            };
            assert_eq!(heard, Err(Failure::Interrupted), "{i}");
            let took = start.elapsed();
            assert!(
                (least..least + Duration::from_secs(1)).contains(&took),
                "{i} {took:?}"
            );
        });
        drop(imap);
        assert!(server.join().is_ok(), "{i}");
    }
}
