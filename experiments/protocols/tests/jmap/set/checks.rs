//! D21. One reconciliation episode for the uncertain heads of one account.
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
            return;
        }

        // Dropping the future during I/O must not allow an unbudgeted retry.
        *self = Self::Stopped(Failure::Interrupted);
        let floor = match read_flags(client, &client.session(), &requested).await {
            Ok(reply) => {
                if reconcile(pending, &requested, reply).is_none() {
                    *self = Self::Stopped(Failure::UnexpectedResponse);
                    return;
                }
                if !pending.values().any(|op| op.status == Status::Unknown) {
                    *self = Self::finished(pending);
                    return;
                }
                Duration::ZERO
            }
            Err(Failure::Backoff(floor)) => floor,
            Err(Failure::Interrupted) => Duration::ZERO,
            Err(error) => {
                *self = Self::Stopped(error);
                return;
            }
        };
        if reads >= 2 {
            *self = Self::NeedsReview;
            return;
        }
        // Match the daemon's equal jitter. A server floor may only extend the wait.
        let half_ms = 500_u64 << reads;
        let delay = floor.max(Duration::from_millis(half_ms + random % (half_ms + 1)));
        *self = Self::schedule(clock.get(), delay, reads + 1);
    }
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
    let server = async {
        let wire = status_reply(&listener, "429 Too Many Requests", "Retry-After: 7\r\n").await;
        clock.set(Duration::from_secs(2));
        wire
    };
    let (wire, _) = tokio::join!(server, checks.poll(&client, &mut pending, &clock, 0));
    assert_eq!(wire["methodCalls"][0][0], "Email/get");
    assert_eq!(
        checks,
        Checks::Due {
            at: Duration::from_secs(9),
            reads: 1
        }
    );
    clock.set(Duration::from_millis(8999));
    checks.poll(&client, &mut pending, &clock, 0).await;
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
        checks.poll(&client, &mut pending, &clock, 1000)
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
        checks.poll(&client, &mut pending, &clock, 0)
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
    let error = json!({"sessionState":"session","methodResponses":[["error",{"type":"serverUnavailable"},"s0"]]}).to_string();
    tokio::join!(
        serve(&listener, "POST /api", &error, false),
        checks.poll(&client, &mut pending, &clock, 0)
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
        checks.poll(&client, &mut pending, &clock, 0)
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
        checks.poll(&client, &mut pending, &clock, 0)
    );
    assert_eq!(checks, Checks::NeedsReview);
    assert!(checks.status().contains("Review pending changes"));
    clock.set(Duration::MAX);
    tokio::select! {
        biased;
        _ = listener.accept() => panic!("retry after exhaustion"),
        _ = checks.poll(&client,&mut pending,&clock,0) => {}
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
        tokio::join!(
            status_reply(&listener, status, headers),
            checks.poll(&client, &mut pending, &clock, 0)
        );
        assert_eq!(checks, Checks::Stopped(reason), "{headers}");
        assert_eq!(pending, uncertain());
    }
}

#[tokio::test]
async fn throttled_write_can_only_schedule_a_read_and_cancellation_stops_it() {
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
        _ = checks.poll(&client,&mut pending,&clock,0) => panic!("read finished before cancellation"),
    }
    assert_eq!(checks, Checks::Stopped(Failure::Interrupted));
    assert_eq!(pending, uncertain());
}
