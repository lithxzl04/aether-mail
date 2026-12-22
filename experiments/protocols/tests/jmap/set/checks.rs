//! D21–23. One reconciliation episode for the uncertain heads of one account.
use super::*;
use std::cell::Cell;

#[derive(Debug, PartialEq, Eq)]
enum Checks {
    Due { at: Duration, reads: u8 },
    Confirmed,
    NeedsReview,
    Stopped(Failure),
}

impl Checks {
    fn schedule(now: Duration, delay: Duration, reads: u8) -> Self {
        match now.checked_add(delay) {
            Some(at) if delay <= Duration::from_secs(60) => Self::Due { at, reads },
            _ => Self::Stopped(Failure::Backoff(delay)),
        }
    }

    fn finished(pending: &Pending) -> Self {
        if pending.is_empty() {
            Self::Confirmed
        } else {
            Self::NeedsReview
        }
    }

    fn status(&self) -> &'static str {
        match self {
            Self::Due { .. } => "Checking read status",
            Self::Confirmed => "Read status confirmed",
            Self::NeedsReview => "Read status still uncertain. Review pending changes.",
            Self::Stopped(Failure::UnsupportedDelay | Failure::Backoff(_)) => {
                "Checks paused. Review the server retry delay."
            }
            Self::Stopped(_) => "Checks stopped. Check account access and review pending changes.",
        }
    }

    async fn poll(
        &mut self,
        client: &Client,
        pending: &mut Pending,
        clock: &Cell<Duration>,
        random: u64,
        store: &mut String,
    ) {
        let Self::Due { at, reads } = *self else {
            return;
        };
        if clock.get() < at {
            return;
        }
        let requested: Pending = pending
            .iter()
            .filter(|(_, op)| op.status == Status::Unknown)
            .map(|(&id, &op)| (id, op))
            .collect();
        if requested.is_empty() {
            *self = Self::finished(pending);
            *store = save(self, pending, clock.get());
            return;
        }

        // Match the daemon's equal jitter. A server floor may only extend the wait.
        let half_ms = 500_u64 << reads;
        let local = Duration::from_millis(half_ms + random % (half_ms + 1));
        let next = |floor: Duration| {
            if reads >= 2 {
                Self::NeedsReview
            } else {
                Self::schedule(clock.get(), floor.max(local), reads + 1)
            }
        };
        // D22. Spend the read durably before sending it. A cancelled, crashed or
        // locked read then resumes as an inconclusive one and never gets a refund.
        *self = next(Duration::ZERO);
        *store = save(self, pending, clock.get());
        *self = match read_flags(client, &client.session(), &requested).await {
            Ok(reply) => match reconcile(pending, &requested, reply) {
                None => Self::Stopped(Failure::UnexpectedResponse),
                Some(_) if pending.values().any(|op| op.status == Status::Unknown) => {
                    next(Duration::ZERO)
                }
                Some(_) => Self::finished(pending),
            },
            Err(Failure::Backoff(floor)) => next(floor),
            Err(Failure::Interrupted) => next(Duration::ZERO),
            Err(error) => Self::Stopped(error),
        };
        *store = save(self, pending, clock.get());
    }
}

// D22. One record holds the queue, the spent reads and the remaining wait, written
// together. A deadline cannot be saved: process clocks restart and wall clocks step.
fn save(checks: &Checks, pending: &Pending, now: Duration) -> String {
    let stage = match checks {
        // Round up so that reloading never shortens the wait.
        Checks::Due { at, reads } => json!([
            reads,
            u64::try_from(at.saturating_sub(now).as_nanos().div_ceil(1_000_000))
                .unwrap_or(u64::MAX)
        ]),
        Checks::Confirmed | Checks::NeedsReview => json!("done"),
        // shortcut: a stop keeps only its user-visible class. Save the reason once diagnostics need it.
        Checks::Stopped(Failure::UnsupportedDelay | Failure::Backoff(_)) => json!("paused"),
        Checks::Stopped(_) => json!("stopped"),
    };
    let queue: serde_json::Map<String, Value> = pending
        .iter()
        .map(|(id, op)| {
            let status = format!("{:?}", op.status);
            (id.to_string(), json!([op.revision, op.seen, status]))
        })
        .collect();
    json!({"checks": stage, "pending": queue}).to_string()
}

// The deadline and the review outcome are recomputed. A damaged record is refused whole.
fn load(saved: &str, now: Duration) -> Option<(Checks, Pending)> {
    let record: Value = serde_json::from_str(saved).ok()?;
    let mut pending = Pending::new();
    for (id, op) in record["pending"].as_object()? {
        let [revision, seen, status] = op.as_array()?.as_slice() else {
            return None;
        };
        let status = match status.as_str()? {
            "Ready" => Status::Ready,
            "Unknown" => Status::Unknown,
            "Refresh" => Status::Refresh,
            "Blocked" => Status::Blocked,
            _ => return None,
        };
        // shortcut: fixture IDs are static. A real store scopes owned IDs by account and epoch.
        let id = ["A", "B"].into_iter().find(|known| known == id)?;
        let (revision, seen) = (revision.as_u64()?, seen.as_bool()?);
        pending.insert(
            id,
            Intent {
                revision,
                seen,
                status,
            },
        );
    }
    let checks = match &record["checks"] {
        Value::Array(due) => match due.as_slice() {
            // schedule applies the 60-second cap again.
            [reads, wait] => Checks::schedule(
                now,
                Duration::from_millis(wait.as_u64()?),
                u8::try_from(reads.as_u64()?).ok().filter(|&r| r <= 2)?,
            ),
            _ => return None,
        },
        stage => match stage.as_str()? {
            "done" => Checks::finished(&pending),
            "paused" => Checks::Stopped(Failure::UnsupportedDelay),
            "stopped" => Checks::Stopped(Failure::Unavailable),
            _ => return None,
        },
    };
    Some((checks, pending))
}

fn uncertain() -> Pending {
    let mut pending = flags();
    for op in pending.values_mut() {
        op.status = Status::Unknown;
    }
    pending
}

async fn status_reply(listener: &TcpListener, status: &str, headers: &str) -> Value {
    let response = format!("{headers}Content-Length: 0\r\n\r\n");
    serve_status(listener, "POST /api", status, &response, false).await
}

fn observed(list: Value) -> String {
    json!({"sessionState":"session","methodResponses":[["Email/get",{
        "accountId":"a","state":"fresh","list":list,"notFound":[]},"s0"]]})
    .to_string()
}

#[tokio::test]
async fn rate_limit_then_partial_confirmation_only_rechecks_unresolved_ids() {
    let (client, listener) = session().await;
    let mut pending = uncertain();
    let mut checks = Checks::schedule(Duration::ZERO, Duration::ZERO, 0);
    let clock = Cell::new(Duration::ZERO);
    let mut store = String::new();
    let server = async {
        let wire = status_reply(&listener, "429 Too Many Requests", "Retry-After: 7\r\n").await;
        clock.set(Duration::from_secs(2));
        wire
    };
    let (wire, _) = tokio::join!(
        server,
        checks.poll(&client, &mut pending, &clock, 0, &mut store)
    );
    assert_eq!(wire["methodCalls"][0][0], "Email/get");
    assert_eq!(
        checks,
        Checks::Due {
            at: Duration::from_secs(9),
            reads: 1
        }
    );
    clock.set(Duration::from_millis(8999));
    checks
        .poll(&client, &mut pending, &clock, 0, &mut store)
        .await;
    assert_eq!(pending, uncertain());
    assert_eq!(
        checks,
        Checks::Due {
            at: Duration::from_secs(9),
            reads: 1
        }
    );

    clock.set(Duration::from_secs(9));
    let body = observed(
        json!([{"id":"A","keywords":{"$seen":true}},{"id":"B","keywords":{"$seen":true}}]),
    );
    tokio::join!(
        serve(&listener, "POST /api", &body, false),
        checks.poll(&client, &mut pending, &clock, 1000, &mut store)
    );
    assert_eq!(pending, Pending::from([("B", uncertain()["B"])]));
    assert_eq!(
        checks,
        Checks::Due {
            at: Duration::from_secs(11),
            reads: 2
        }
    );

    clock.set(Duration::from_secs(11));
    let body = observed(json!([{"id":"B","keywords":{}}]));
    let (wire, _) = tokio::join!(
        serve(&listener, "POST /api", &body, false),
        checks.poll(&client, &mut pending, &clock, 0, &mut store)
    );
    assert_eq!(wire["methodCalls"][0][1]["ids"], json!(["B"]));
    assert!(pending.is_empty());
    assert_eq!(checks, Checks::Confirmed);
}

#[tokio::test]
async fn persistent_uncertainty_stops_even_after_a_large_clock_jump() {
    let (client, listener) = session().await;
    let mut checks = Checks::schedule(Duration::ZERO, Duration::ZERO, 0);
    let mut pending = uncertain();
    let clock = Cell::new(Duration::ZERO);
    let mut store = String::new();
    let error = json!({"sessionState":"session","methodResponses":[["error",{"type":"serverUnavailable"},"s0"]]}).to_string();
    tokio::join!(
        serve(&listener, "POST /api", &error, false),
        checks.poll(&client, &mut pending, &clock, 0, &mut store)
    );
    assert_eq!(
        checks,
        Checks::Due {
            at: Duration::from_millis(500),
            reads: 1
        }
    );
    clock.set(Duration::from_millis(500));
    tokio::join!(
        status_reply(&listener, "503 Service Unavailable", "Retry-After: 0\r\n"),
        checks.poll(&client, &mut pending, &clock, 0, &mut store)
    );
    assert_eq!(
        checks,
        Checks::Due {
            at: Duration::from_millis(1500),
            reads: 2
        }
    );
    clock.set(Duration::from_millis(1500));
    let body = observed(json!([{"id":"A","keywords":{}},{"id":"B","keywords":{"$seen":true}}]));
    tokio::join!(
        serve(&listener, "POST /api", &body, false),
        checks.poll(&client, &mut pending, &clock, 0, &mut store)
    );
    assert_eq!(checks, Checks::NeedsReview);
    assert!(checks.status().contains("Review pending changes"));
    clock.set(Duration::MAX);
    tokio::select! {
        biased;
        _ = listener.accept() => panic!("retry after exhaustion"),
        _ = checks.poll(&client,&mut pending,&clock,0,&mut store) => {}
    }
    assert_eq!(pending, uncertain());
    assert_eq!(
        write(&client.session(), &mut pending, "fresh").await,
        Err(Failure::Unavailable)
    );
}

#[tokio::test]
async fn unsafe_retry_delays_and_permanent_errors_stop_without_dropping_intent() {
    let (client, listener) = session().await;
    for (status, headers, reason) in [
        (
            "429 Too Many Requests",
            "Retry-After: 61\r\n",
            Failure::Backoff(Duration::from_secs(61)),
        ),
        (
            "429 Too Many Requests",
            "Retry-After: 2\r\nRetry-After: 3\r\n",
            Failure::UnsupportedDelay,
        ),
        (
            "429 Too Many Requests",
            "Retry-After: +1\r\n",
            Failure::UnsupportedDelay,
        ),
        (
            "429 Too Many Requests",
            "Retry-After: 18446744073709551616\r\n",
            Failure::UnsupportedDelay,
        ),
        (
            "503 Service Unavailable",
            "Retry-After: Thu, 31 Dec 2099 23:59:59 GMT\r\n",
            Failure::UnsupportedDelay,
        ),
        ("403 Forbidden", "", Failure::UnexpectedResponse),
    ] {
        let mut checks = Checks::schedule(Duration::ZERO, Duration::ZERO, 0);
        let mut pending = uncertain();
        let clock = Cell::new(Duration::ZERO);
        let mut store = String::new();
        tokio::join!(
            status_reply(&listener, status, headers),
            checks.poll(&client, &mut pending, &clock, 0, &mut store)
        );
        assert_eq!(checks, Checks::Stopped(reason), "{headers}");
        assert_eq!(pending, uncertain());
    }
}

#[tokio::test]
async fn throttled_write_can_only_schedule_a_read_and_cancellation_spends_it() {
    let (client, listener) = session().await;
    let session = client.session();
    let mut pending = flags();
    let (wire, result) = tokio::join!(
        status_reply(&listener, "429 Too Many Requests", "Retry-After: 3\r\n"),
        write(&session, &mut pending, "before")
    );
    assert_eq!(wire["methodCalls"][0][0], "Email/set");
    let Err(Failure::Backoff(delay)) = result else {
        panic!("missing server delay")
    };
    assert_eq!(pending, uncertain());
    assert_eq!(
        write(&session, &mut pending, "before").await,
        Err(Failure::Unavailable)
    );

    let clock = Cell::new(Duration::ZERO);
    let mut store = String::new();
    let mut checks = Checks::schedule(clock.get(), delay, 0);
    assert_eq!(
        checks,
        Checks::Due {
            at: Duration::from_secs(3),
            reads: 0
        }
    );
    clock.set(Duration::from_secs(3));
    // Cancel after the peer reads the request, before a complete response is available.
    tokio::select! {
        biased;
        wire = serve_wire(&listener, "POST /api", "Content-Length: 20\r\n\r\n{", false) =>
            assert_eq!(wire["methodCalls"][0][0],"Email/get"),
        _ = checks.poll(&client,&mut pending,&clock,0,&mut store) => panic!("read finished before cancellation"),
    }
    // D21 stopped here. D22 saved the spent read first, so the wait resumes.
    let spent = Checks::Due {
        at: Duration::from_millis(3500),
        reads: 1,
    };
    assert_eq!(load(&store, clock.get()), Some((spent, uncertain())));
    assert_eq!(pending, uncertain());
}

// Fail on any connection while polling.
async fn no_request(
    checks: &mut Checks,
    client: &Client,
    listener: &TcpListener,
    pending: &mut Pending,
    clock: &Cell<Duration>,
    store: &mut String,
) {
    tokio::select! {
        biased;
        _ = listener.accept() => panic!("read before the saved wait or after the budget"),
        _ = checks.poll(client, pending, clock, 0, store) => {}
    }
}

#[tokio::test]
async fn restart_and_relock_keep_spent_reads_and_the_server_wait() {
    let (client, listener) = session().await;
    let clock = Cell::new(Duration::ZERO);
    let mut pending = uncertain();
    let mut checks = Checks::schedule(clock.get(), Duration::ZERO, 0);
    let mut store = save(&checks, &pending, clock.get());
    let server = async {
        status_reply(&listener, "429 Too Many Requests", "Retry-After: 7\r\n").await;
        clock.set(Duration::from_secs(2));
    };
    tokio::join!(
        server,
        checks.poll(&client, &mut pending, &clock, 0, &mut store)
    );
    let queue = r#""pending":{"A":[1,true,"Unknown"],"B":[1,false,"Unknown"]}"#;
    assert_eq!(store, format!(r#"{{"checks":[1,7000],{queue}}}"#));

    // Restart: a new process with a rediscovered session and a new clock origin.
    drop((client, listener, checks, pending));
    let (client, listener) = session().await;
    let clock = Cell::new(Duration::ZERO);
    let (mut checks, mut pending) = load(&store, clock.get()).unwrap();
    let due = |at, reads| Checks::Due {
        at: Duration::from_millis(at),
        reads,
    };
    assert_eq!((&checks, &pending), (&due(7000, 1), &uncertain()));
    assert_eq!(checks.status(), "Checking read status");
    clock.set(Duration::from_millis(6999));
    no_request(
        &mut checks,
        &client,
        &listener,
        &mut pending,
        &clock,
        &mut store,
    )
    .await;

    let neither = observed(json!([{"id":"A","keywords":{}},{"id":"B","keywords":{"$seen":true}}]));
    clock.set(Duration::from_secs(7));
    tokio::join!(
        serve(&listener, "POST /api", &neither, false),
        checks.poll(&client, &mut pending, &clock, 0, &mut store)
    );
    assert_eq!(checks, due(8000, 2));

    // Lock while waiting and unlock after the old due time. The saved wait restarts in full.
    drop((checks, pending));
    clock.set(Duration::from_secs(9));
    let (mut checks, mut pending) = load(&store, clock.get()).unwrap();
    assert_eq!(checks, due(10_000, 2));
    clock.set(Duration::from_millis(9999));
    no_request(
        &mut checks,
        &client,
        &listener,
        &mut pending,
        &clock,
        &mut store,
    )
    .await;
    clock.set(Duration::from_secs(10));
    tokio::join!(
        serve(&listener, "POST /api", &neither, false),
        checks.poll(&client, &mut pending, &clock, 0, &mut store)
    );
    assert_eq!(checks, Checks::NeedsReview);
    assert_eq!(store, format!(r#"{{"checks":"done",{queue}}}"#));

    // A restart after the last read keeps the review prompt and sends nothing.
    let (client, listener) = session().await;
    let clock = Cell::new(Duration::MAX);
    let (mut checks, mut pending) = load(&store, clock.get()).unwrap();
    assert_eq!(
        checks.status(),
        "Read status still uncertain. Review pending changes."
    );
    no_request(
        &mut checks,
        &client,
        &listener,
        &mut pending,
        &clock,
        &mut store,
    )
    .await;
    assert_eq!(pending, uncertain());
    assert_eq!(
        write(&client.session(), &mut pending, "fresh").await,
        Err(Failure::Unavailable)
    );
}

#[tokio::test]
async fn locking_during_each_read_spends_the_budget() {
    let (client, listener) = session().await;
    let clock = Cell::new(Duration::ZERO);
    let first = Checks::schedule(clock.get(), Duration::ZERO, 0);
    let mut store = save(&first, &uncertain(), clock.get());
    let mut waits = Vec::new();
    for _ in 0..4 {
        // Unlock reloads the record. Lock once the server has the request.
        let (mut checks, mut pending) = load(&store, clock.get()).unwrap();
        let Checks::Due { at, .. } = checks else {
            break;
        };
        waits.push(at - clock.get());
        clock.set(at);
        tokio::select! {
            biased;
            _ = serve_wire(&listener, "POST /api", "Content-Length: 20\r\n\r\n{", false) => {}
            _ = checks.poll(&client,&mut pending,&clock,0,&mut store) => panic!("read finished before the lock"),
        }
    }
    assert_eq!(waits, [0, 500, 1000].map(Duration::from_millis));
    let (mut checks, mut pending) = load(&store, clock.get()).unwrap();
    assert_eq!((&checks, &pending), (&Checks::NeedsReview, &uncertain()));
    clock.set(Duration::MAX);
    no_request(
        &mut checks,
        &client,
        &listener,
        &mut pending,
        &clock,
        &mut store,
    )
    .await;
}

#[test]
fn damaged_records_never_grant_a_fresh_budget() {
    let now = Duration::from_secs(5);
    let due = Checks::Due {
        at: now + Duration::from_secs(7),
        reads: 2,
    };
    let saved = save(&due, &uncertain(), now);
    assert_eq!(load(&saved, now), Some((due, uncertain())));
    for bad in [
        saved[..saved.len() - 1].to_owned(),
        saved.replace("[2,", "[3,"),
        saved.replace("[2,7000]", "[2]"),
        saved.replace("[2,7000]", r#""resume""#),
        saved.replace("Unknown", "Sent"),
        saved.replace(r#""A""#, r#""C""#),
    ] {
        assert_eq!(load(&bad, now), None, "{bad}");
    }
    let long = saved.replace("7000", "61000");
    let paused = Checks::Stopped(Failure::Backoff(Duration::from_secs(61)));
    assert_eq!(load(&long, now).unwrap().0, paused);
    for stop in [paused, Checks::Stopped(Failure::UnexpectedResponse)] {
        let (loaded, _) = load(&save(&stop, &uncertain(), now), now).unwrap();
        assert_eq!(loaded.status(), stop.status());
    }
}

// D23. The claim and the first episode record are saved before the write leaves the process.
async fn write_saved(
    session: &Session,
    pending: &mut Pending,
    base: &str,
    store: &mut String,
) -> Result<bool, Failure> {
    let first = |delay, queue: &Pending| {
        save(
            &Checks::schedule(Duration::ZERO, delay, 0),
            queue,
            Duration::ZERO,
        )
    };
    let before = store.clone();
    let result = write_with(session, pending, base, |queue| {
        *store = first(Duration::ZERO, queue);
    })
    .await;
    *store = match &result {
        // Refused before any I/O, with or without a claim. The record stays as it was.
        Err(Failure::Unavailable) => before,
        Err(Failure::Backoff(delay)) => first(*delay, pending),
        _ => first(Duration::ZERO, pending),
    };
    result
}

#[tokio::test]
async fn lock_during_a_flag_write_reloads_it_as_uncertain() {
    let (client, listener) = session().await;
    let session = client.session();
    let mut pending = flags();
    // The queued edits exist before the write, with no episode yet.
    let mut store = save(&Checks::Confirmed, &pending, Duration::ZERO);
    tokio::select! {
        biased;
        wire = serve_wire(&listener, "POST /api", "Content-Length: 20\r\n\r\n{", false) =>
            assert_eq!(wire["methodCalls"][0][0],"Email/set"),
        _ = write_saved(&session,&mut pending,"before",&mut store) => panic!("write finished before the lock"),
    }

    // Unlock. The write may have landed, so the only request allowed next is a read.
    let clock = Cell::new(Duration::ZERO);
    let (mut checks, mut pending) = load(&store, clock.get()).unwrap();
    let first = Checks::Due {
        at: Duration::ZERO,
        reads: 0,
    };
    assert_eq!((&checks, &pending), (&first, &uncertain()));
    tokio::select! {
        biased;
        _ = listener.accept() => panic!("resent an uncertain write"),
        result = write_saved(&session,&mut pending,"before",&mut store) => assert_eq!(result, Err(Failure::Unavailable)),
    }
    let both = observed(json!([{"id":"A","keywords":{"$seen":true}},{"id":"B","keywords":{}}]));
    let (wire, _) = tokio::join!(
        serve(&listener, "POST /api", &both, false),
        checks.poll(&client, &mut pending, &clock, 0, &mut store)
    );
    assert_eq!(wire["methodCalls"][0][0], "Email/get");
    assert_eq!(
        load(&store, clock.get()),
        Some((Checks::Confirmed, Pending::new()))
    );
}

#[tokio::test]
async fn throttled_write_saves_its_delay_and_a_refused_write_keeps_the_record() {
    // A request over maxSizeRequest is refused after the claim but never sent. No episode starts.
    let (small, _) = session_with(|s| s["capabilities"][CORE]["maxSizeRequest"] = json!(1)).await;
    let mut pending = flags();
    let mut store = String::new();
    assert_eq!(
        write_saved(&small.session(), &mut pending, "before", &mut store).await,
        Err(Failure::Unavailable)
    );
    assert_eq!((store.as_str(), &pending), ("", &flags()));

    let (client, listener) = session().await;
    let session = client.session();
    let (_, result) = tokio::join!(
        status_reply(&listener, "429 Too Many Requests", "Retry-After: 3\r\n"),
        write_saved(&session, &mut pending, "before", &mut store)
    );
    assert_eq!(result, Err(Failure::Backoff(Duration::from_secs(3))));
    let saved = store.clone();
    assert_eq!(
        write_saved(&session, &mut pending, "before", &mut store).await,
        Err(Failure::Unavailable)
    );
    assert_eq!(store, saved);
    // After a restart the first read still waits for the write's delay.
    let first = Checks::Due {
        at: Duration::from_secs(3),
        reads: 0,
    };
    assert_eq!(load(&store, Duration::ZERO), Some((first, uncertain())));
}
