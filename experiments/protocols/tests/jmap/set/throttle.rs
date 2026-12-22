//! D25. A server's pause holds for every account and request path of the login it answered.
use super::*;

const BUSY: &str = "429 Too Many Requests";

// Fail on any connection while the call runs.
async fn silent<T>(listener: &TcpListener, call: impl Future<Output = T>) -> T {
    tokio::select! {
        biased;
        _ = listener.accept() => panic!("sent during the pause"),
        result = call => result,
    }
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

#[tokio::test]
async fn throttled_sync_holds_back_writes_checks_and_rediscovery() {
    let (client, listener) = session_with(small_server).await;
    let session = client.session();
    let clock = LoginClock::default();
    let view = shared_view();
    let (wire, page) = tokio::join!(
        status_reply(&listener, BUSY, "Retry-After: 5\r\n"),
        split_page(&clock, &client, &session, &view)
    );
    // The throttled read was for the shared account. Everything below is for account a.
    assert_eq!(wire["methodCalls"][0][1]["accountId"], "shared");
    assert_eq!(page.err(), Some(Failure::Backoff(secs(5))));

    clock.set(Duration::from_millis(4999));
    let mut queue = flags();
    let queued = save(&Checks::Confirmed, &queue, clock.get());
    let mut store = queued.clone();
    let write = write_saved(&clock, &session, &mut queue, "before", &mut store);
    assert_eq!(silent(&listener, write).await, Err(Failure::Waiting));
    // Nothing left the process, so the edits stay ready and no review can follow.
    assert_eq!((&queue, &store), (&flags(), &queued));

    // The check was due at 0. Waiting for the login costs it no read.
    let mut unknown = uncertain();
    let mut checks = Checks::schedule(Duration::ZERO, Duration::ZERO, 0);
    let mut episode = String::new();
    no_request(
        &mut checks,
        &client,
        &listener,
        &mut unknown,
        &clock,
        &mut episode,
    )
    .await;
    let untouched = Checks::Due {
        at: Duration::ZERO,
        reads: 0,
    };
    assert_eq!((&checks, episode.as_str()), (&untouched, ""));

    let discovery = send(&clock, transport().get(client.session_url()));
    assert_eq!(
        silent(&listener, discovery).await.err(),
        Some(Failure::Waiting)
    );

    clock.set(secs(5));
    let (wire, _) = tokio::join!(
        status_reply(&listener, "200 OK", ""),
        write_saved(&clock, &session, &mut queue, "before", &mut store)
    );
    assert_eq!(wire["methodCalls"][0][0], "Email/set");
    let both = observed(json!([{"id":"A","keywords":{"$seen":true}},{"id":"B","keywords":{}}]));
    tokio::join!(
        serve(&listener, "POST /api", &both, false),
        checks.poll(&client, &mut unknown, &clock, 0, &mut episode)
    );
    assert_eq!(checks, Checks::Confirmed);
}

#[tokio::test]
async fn throttled_write_holds_back_sync_across_a_restart() {
    let (client, listener) = session_with(|s| {
        small_server(s);
        s["state"] = json!("fresh");
    })
    .await;
    let session = client.session();
    let clock = LoginClock::default();
    clock.set(secs(1));
    let mut queue = flags();
    let mut store = String::new();
    let (_, result) = tokio::join!(
        status_reply(&listener, BUSY, "Retry-After: 3\r\n"),
        write_saved(&clock, &session, &mut queue, "before", &mut store)
    );
    assert_eq!(result, Err(Failure::Backoff(secs(3))));

    let view = shared_view();
    clock.set(Duration::from_millis(3999));
    let page = silent(&listener, split_page(&clock, &client, &session, &view)).await;
    assert_eq!(page.err(), Some(Failure::Waiting));

    // A new process has a new clock origin and only the saved wait.
    let clock = LoginClock::restore(Duration::ZERO, clock.saved.get());
    clock.set(Duration::from_millis(2999));
    let page = silent(&listener, split_page(&clock, &client, &session, &view)).await;
    assert_eq!(page.err(), Some(Failure::Waiting));

    clock.set(secs(3));
    let server = async {
        changes_reply(&listener, "fresh", 2, "kept").await;
        get_reply(&listener, "kept").await;
    };
    let (_, page) = tokio::join!(server, split_page(&clock, &client, &session, &view));
    assert_eq!(page.unwrap().checkpoint.cursor(), Some("kept"));
    // The pause is over, so the next unlock does not repeat it.
    assert_eq!(clock.saved.get(), 0);
}

#[tokio::test]
async fn throttled_rediscovery_holds_back_the_login() {
    let (client, listener) = session_with(small_server).await;
    let mut session = (*client.session()).clone();
    let clock = LoginClock::default();
    let view = shared_view();
    let server = async {
        changes_reply(&listener, "fresh", 2, "discarded").await;
        let busy = "Retry-After: 4\r\nContent-Length: 0\r\n\r\n";
        let status = "503 Service Unavailable";
        serve_status(&listener, "GET /.well-known/jmap", status, busy, false).await;
    };
    let (_, page) = tokio::join!(server, recover_page(&clock, &client, &mut session, &view));
    assert_eq!(page.err(), Some(Failure::Backoff(secs(4))));
    assert_eq!(session.state(), "session");

    clock.set(Duration::from_millis(3999));
    let mut queue = flags();
    let write = write(&clock, &session, &mut queue, "before");
    assert_eq!(silent(&listener, write).await, Err(Failure::Waiting));
    assert_eq!(queue, flags());
}

#[tokio::test]
async fn overlapping_replies_never_shorten_a_pause() {
    let (client, listener) = session().await;
    let session = client.session();
    let long = (BUSY, "Retry-After: 7\r\n");
    for (first, second) in [
        (long, (BUSY, "Retry-After: 2\r\n")),
        ((BUSY, "Retry-After: 2\r\n"), long),
        (long, ("200 OK", "")),
    ] {
        let clock = LoginClock::default();
        let call = || send(&clock, transport().post(session.api_url()).body("{}"));
        // Both requests pass the gate before the first reply arrives.
        let server = async {
            status_reply(&listener, first.0, first.1).await;
            status_reply(&listener, second.0, second.1).await;
        };
        let (_, a, b) = tokio::join!(server, call(), call());
        let throttled =
            |reply: &Result<_, _>| matches!(reply, Err(Failure::Backoff(d)) if *d == secs(7));
        assert!(throttled(&a) != throttled(&b), "{first:?} {second:?}");
        assert_eq!(clock.until.get(), secs(7), "{first:?} {second:?}");
        assert_eq!(clock.saved.get(), 7000);
    }
}

#[tokio::test]
async fn long_delays_are_honored_and_unreadable_ones_have_no_end() {
    let (client, listener) = session_with(small_server).await;
    let session = client.session();
    let view = shared_view();
    let year = secs(365 * 24 * 60 * 60);
    for (headers, failure, reopens) in [
        // No stated delay. Each path keeps only its own backoff.
        ("", Failure::Backoff(Duration::ZERO), Some(Duration::ZERO)),
        // Over D21's 60-second cap for checks, but still a readable minimum for the login.
        (
            "Retry-After: 3600\r\n",
            Failure::Backoff(secs(3600)),
            Some(secs(3600)),
        ),
        (
            "Retry-After: Thu, 31 Dec 2099 23:59:59 GMT\r\n",
            Failure::UnsupportedDelay,
            None,
        ),
        (
            "Retry-After: 18446744073709551616\r\n",
            Failure::UnsupportedDelay,
            None,
        ),
    ] {
        let clock = LoginClock::default();
        let (_, page) = tokio::join!(
            status_reply(&listener, BUSY, headers),
            split_page(&clock, &client, &session, &view)
        );
        assert_eq!(page.err(), Some(failure), "{headers}");
        let restarted = LoginClock::restore(Duration::ZERO, clock.saved.get());
        for clock in [clock, restarted] {
            if let Some(at) = reopens {
                clock.set(at.saturating_sub(Duration::from_millis(1)));
                assert_eq!(clock.paused(), !at.is_zero(), "{headers}");
                clock.set(at);
                assert!(!clock.paused(), "{headers}");
            } else {
                clock.set(year);
                let page = silent(&listener, split_page(&clock, &client, &session, &view)).await;
                assert_eq!(page.err(), Some(Failure::Waiting), "{headers}");
            }
        }
    }
}

// D26. No date here is near the real time, so any use of the local clock changes a result.
#[tokio::test]
async fn retry_dates_are_measured_from_the_servers_own_date() {
    let (client, listener) = session_with(small_server).await;
    let session = client.session();
    let view = shared_view();
    let sent = "Date: Sun, 06 Nov 1994 08:49:37 GMT\r\n";
    for (date, retry, expected) in [
        (sent, "Sun, 06 Nov 1994 08:49:42 GMT", Ok(5)),
        // The two obsolete formats, which a recipient must still accept.
        (sent, "Sunday, 06-Nov-94 08:49:42 GMT", Ok(5)),
        (sent, "Sun Nov  6 08:49:42 1994", Ok(5)),
        (
            "Date: Sun Nov  6 08:49:37 1994\r\n",
            "Sun, 06 Nov 1994 08:49:42 GMT",
            Ok(5),
        ),
        // Across midnight and past D21's cap for checks.
        (sent, "Mon, 07 Nov 1994 08:49:37 GMT", Ok(86_400)),
        // A server clock far ahead of the local one.
        (
            "Date: Thu, 31 Dec 2099 23:59:50 GMT\r\n",
            "Thu, 31 Dec 2099 23:59:59 GMT",
            Ok(9),
        ),
        // Now, and already past.
        (sent, "Sun, 06 Nov 1994 08:49:37 GMT", Ok(0)),
        (sent, "Sun, 06 Nov 1994 08:49:36 GMT", Ok(0)),
        // Nothing safe to measure from.
        ("", "Sun, 06 Nov 1994 08:49:42 GMT", Err(())),
        (
            "Date: yesterday\r\n",
            "Sun, 06 Nov 1994 08:49:42 GMT",
            Err(()),
        ),
        (
            "Date: Sun, 06 Nov 1994 08:49:37 GMT\r\nDate: Sun, 06 Nov 1994 08:49:41 GMT\r\n",
            "Sun, 06 Nov 1994 08:49:42 GMT",
            Err(()),
        ),
        // Not an HTTP date.
        (sent, "Sun, 06 Nov 1994 08:49:42 +0100", Err(())),
    ] {
        let case = format!("{date}{retry}");
        let clock = LoginClock::default();
        clock.set(secs(100));
        let headers = format!("{date}Retry-After: {retry}\r\n");
        let (_, page) = tokio::join!(
            status_reply(&listener, BUSY, &headers),
            split_page(&clock, &client, &session, &view)
        );
        let (failure, until) = match expected {
            Ok(wait) => (Failure::Backoff(secs(wait)), secs(100 + wait)),
            Err(()) => (Failure::UnsupportedDelay, Duration::MAX),
        };
        assert_eq!(page.err(), Some(failure), "{case}");
        assert_eq!(clock.until.get(), until, "{case}");
    }
}
