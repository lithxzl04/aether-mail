//! The event source of the JMAP adapter against a scripted HTTPS peer (ADR-0027).
use super::*;
use std::{future::pending, pin::pin};
use tokio::time::sleep;

const ASKED: &str = "GET /events?types=Email&closeafter=no&ping=60";
const OPEN: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\n\r\n";
/// As long as the user waits before something else comes.
const MOMENT: Duration = Duration::from_millis(150);

/// What the peer does with the connection for events.
enum Act {
    Say(String),
    Wait(Duration),
}
use Act::{Say, Wait};

fn say(text: &str) -> Act {
    Say(text.to_owned())
}

/// An event with the new state of one account's mail.
fn state(account: &str, kind: &str, state: &str) -> String {
    let data = json!({"@type":"StateChange","changed":{(account):{(kind):state}}});
    format!("event: state\ndata: {data}\n\n")
}

/// Answers the session and a delta that ends at `s1`, and then plays each script on a connection
/// for events. Other requests are answered as well. Returns how often events were asked for.
async fn peer(url: Value, scripts: Vec<Vec<Act>>) -> (Jmap, JoinHandle<usize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (mut scripts, mut asked) = (scripts.into_iter(), 0);
        let mut playing = Vec::new();
        // The test is over once nobody connects any more.
        while let Ok(mut conn) = timeout(Duration::from_secs(3), accept(&listener)).await {
            let request = receive(&mut conn).await.unwrap();
            assert_eq!(request.login, BASIC);
            let response = match request.line.as_str() {
                DISCOVER => {
                    let mut doc = session(3);
                    doc["eventSourceUrl"] = url.clone();
                    doc
                }
                "POST /api" => delta("s1", "s1", &[], &[], &[]),
                line => {
                    assert_eq!(line, ASKED);
                    asked += 1;
                    let script = scripts.next().expect("asked again");
                    playing.push(tokio::spawn(async move {
                        for act in script {
                            match act {
                                Say(text) => {
                                    // The client may be gone.
                                    let _ = conn.write_all(text.as_bytes()).await;
                                    let _ = conn.flush().await;
                                }
                                Wait(time) => sleep(time).await,
                            }
                        }
                    }));
                    continue;
                }
            };
            answer(&mut conn, response, true).await;
        }
        playing.iter().for_each(|script| script.abort());
        asked
    });
    (jmap("localhost", port, false), server)
}

fn url() -> Value {
    json!("/events?types={types}&closeafter={closeafter}&ping={ping}")
}

/// Reads up to `s1`, as a round does.
async fn look(jmap: &mut Jmap) {
    assert_eq!(jmap.folders().await.unwrap(), ["a"]);
    let page = jmap.page("a", Position::Since("s1"), 3).await.unwrap();
    assert!(page.changes.is_empty());
}

/// A limit shows a hint that never comes.
async fn listen(jmap: &mut Jmap) -> Result<Option<String>, Failure> {
    let never = pin!(pending());
    let heard = timeout(Duration::from_secs(8), jmap.listen(never)).await;
    heard.expect("it heard nothing")
}

/// The same, but the user wants something after a moment.
async fn interrupted(jmap: &mut Jmap) -> Result<Option<String>, Failure> {
    jmap.listen(pin!(sleep(MOMENT))).await
}

fn news() -> Result<Option<String>, Failure> {
    Ok(Some("a".into()))
}

#[test]
fn a_new_state_is_a_hint_and_the_request_stays_open() {
    run(async {
        // Nothing of this is news: a sign of life, a comment, the known state, another account,
        // another kind, and what cannot be read.
        let noise = [
            "event: ping\ndata: {\"interval\":60000}\n\n: hello\n\n".to_owned(),
            state("a", "Email", "s1"),
            state("b", "Email", "s2"),
            state("a", "Mailbox", "s2"),
            "data: {\n\n\n\ndata\n\n".into(),
        ];
        let event = state("a", "Email", "s2").replace('\n', "\r\n");
        let (begin, end) = event.split_at(event.len() - 1);
        let script = vec![
            say(OPEN),
            Say(noise.concat()),
            Wait(MOMENT * 3),
            // In two parts, and the end comes while nobody listens.
            say(begin),
            Wait(MOMENT),
            Say(format!("{end}{}", noise[0])),
            Wait(MOMENT * 4),
            Say(state("a", "Email", "s3") + &state("a", "Email", "s1")),
            Wait(MOMENT),
            Say(state("a", "Email", "s4")),
            Wait(Duration::from_secs(9)),
        ];
        let (mut jmap, server) = peer(url(), vec![script]).await;
        look(&mut jmap).await;
        let start = Instant::now();
        assert_eq!(interrupted(&mut jmap).await, Ok(None));
        assert_eq!(listen(&mut jmap).await, news());
        let took = start.elapsed();
        assert!((MOMENT * 4..MOMENT * 7).contains(&took), "{took:?}");
        // The login is free for others meanwhile.
        look(&mut jmap).await;
        // The newest one counts, and that is known.
        assert_eq!(listen(&mut jmap).await, news());
        assert!(start.elapsed() >= MOMENT * 9);
        drop(jmap);
        assert_eq!(server.await.unwrap(), 1);
    });
}

#[test]
fn a_server_that_answers_only_with_its_first_event_is_heard() {
    run(async {
        let script = vec![
            Wait(MOMENT * 4),
            Say(OPEN.to_owned() + &state("a", "Email", "s2")),
            Wait(Duration::from_secs(9)),
        ];
        let (mut jmap, server) = peer(url(), vec![script]).await;
        look(&mut jmap).await;
        for _ in 0..2 {
            assert_eq!(interrupted(&mut jmap).await, Ok(None));
            look(&mut jmap).await;
        }
        assert_eq!(listen(&mut jmap).await, news());
        drop(jmap);
        assert_eq!(server.await.unwrap(), 1);
    });
}

#[test]
fn a_server_without_events_is_asked_once_and_the_login_goes_nowhere_else() {
    let raw = |head: &str| vec![vec![Say(format!("HTTP/1.1 {head}\r\n\r\n"))]];
    // Too long, so what follows on the same connection is not heard any more.
    let long = vec![
        Say(format!("{OPEN}data: {}", "x".repeat(80 << 10))),
        Wait(MOMENT / 2),
        Say(format!("\n\n{}", state("a", "Email", "s2"))),
        Wait(Duration::from_secs(9)),
    ];
    let cases = [
        (url(), raw("404 No\r\nContent-Length: 0"), 1),
        (url(), raw("401 No\r\nContent-Length: 0"), 1),
        (
            url(),
            raw("302 Found\r\nLocation: /other\r\nContent-Length: 0"),
            1,
        ),
        (
            url(),
            raw("200 OK\r\nContent-Type: text/html\r\nContent-Length: 0"),
            1,
        ),
        (url(), vec![long], 1),
        (Value::Null, vec![], 0),
        (json!("/events?types={types}&more={more}"), vec![], 0),
        (json!("https://example.test/events"), vec![], 0),
        (json!("http://localhost/events"), vec![], 0),
    ];
    run(async {
        let mut running = tokio::task::JoinSet::new();
        for (i, (url, scripts, expected)) in cases.into_iter().enumerate() {
            running.spawn(async move {
                let (mut jmap, server) = peer(url, scripts).await;
                look(&mut jmap).await;
                for _ in 0..3 {
                    assert_eq!(interrupted(&mut jmap).await, Ok(None), "{i}");
                    look(&mut jmap).await;
                }
                drop(jmap);
                assert_eq!(server.await.unwrap(), expected, "{i}");
            });
        }
        while let Some(done) = running.join_next().await {
            done.unwrap();
        }
    });
}

#[test]
fn a_broken_or_silent_connection_is_noticed_and_a_pause_is_passed_on() {
    let busy = "HTTP/1.1 429 Slow\r\nRetry-After: 7\r\nContent-Length: 0\r\n\r\n";
    let pause = Failure::Paused(Some(Duration::from_secs(7)));
    let long = Duration::from_secs(9);
    let cases = [
        (vec![say(busy)], pause),
        (
            vec![say("HTTP/1.1 500 Oh\r\nContent-Length: 0\r\n\r\n")],
            Failure::Interrupted,
        ),
        // It ends, is silent from the start, and becomes silent.
        (vec![say(OPEN)], Failure::Interrupted),
        (vec![Wait(long)], Failure::Interrupted),
        (
            vec![say(OPEN), say(": hello\n\n"), Wait(long)],
            Failure::Interrupted,
        ),
    ];
    run(async {
        let mut running = tokio::task::JoinSet::new();
        for (i, (script, failure)) in cases.into_iter().enumerate() {
            running.spawn(async move {
                let (mut jmap, server) = peer(url(), vec![script]).await;
                look(&mut jmap).await;
                let start = Instant::now();
                assert_eq!(listen(&mut jmap).await, Err(failure), "{i}");
                // The peer itself would hang up after 3 seconds.
                let limit = Duration::from_millis(900)..Duration::from_millis(2500);
                let took = start.elapsed();
                assert_eq!(limit.contains(&took), i > 2, "{i} {took:?}");
                drop(jmap);
                assert_eq!(server.await.unwrap(), 1, "{i}");
            });
        }
        while let Some(done) = running.join_next().await {
            done.unwrap();
        }
    });
}
