//! Synthetic HTTP trials for jmap-client 0.4.5. No provider or application store.
#[path = "jmap/set.rs"]
mod set;

use aether_core::{Checkpoint, Scope};
use jmap_client::{
    URI,
    client::Client,
    core::{
        error::MethodErrorType,
        response::{EmailChangesResponse, MethodResponse, TaggedMethodResponse},
        session::Session,
    },
    email::Property,
};
use serde_json::{Value, json};
use std::{cell::Cell, collections::BTreeSet, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    time::timeout,
};

const CORE: &str = "urn:ietf:params:jmap:core";
const MAIL: &str = "urn:ietf:params:jmap:mail";

// One connection per scripted response. Bound the wait even if the client never connects.
async fn serve(listener: &TcpListener, path: &str, body: &str, chunked: bool) -> Value {
    let response = if chunked {
        format!(
            "Transfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
            body.len()
        )
    } else {
        format!("Content-Length: {}\r\n\r\n{body}", body.len())
    };
    serve_wire(listener, path, &response, false).await
}

async fn serve_wire(
    listener: &TcpListener,
    path: &str,
    response: &str,
    wait_for_close: bool,
) -> Value {
    serve_status(listener, path, "200 OK", response, wait_for_close).await
}

async fn serve_status(
    listener: &TcpListener,
    path: &str,
    status: &str,
    response: &str,
    wait_for_close: bool,
) -> Value {
    timeout(Duration::from_secs(5), async {
        let (socket, _) = listener.accept().await.unwrap();
        let mut peer = BufReader::new(socket);
        let mut line = String::new();
        peer.read_line(&mut line).await.unwrap();
        assert_eq!(line, format!("{path} HTTP/1.1\r\n"));
        let mut size = 0;
        loop {
            line.clear();
            assert_ne!(peer.read_line(&mut line).await.unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                size = value.trim().parse().unwrap();
            }
        }
        assert!(size <= 8192);
        let mut request = vec![0; size];
        peer.read_exact(&mut request).await.unwrap();
        peer.write_all(format!("HTTP/1.1 {status}\r\nConnection: close\r\n{response}").as_bytes())
            .await
            .unwrap();
        if wait_for_close {
            // Withhold the rest of the body until the client rejects it.
            assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
        }
        if size == 0 {
            Value::Null
        } else {
            serde_json::from_slice(&request).unwrap()
        }
    })
    .await
    .unwrap()
}

async fn session() -> (Client, TcpListener) {
    session_with(|_| {}).await
}

fn session_document(url: &str) -> Value {
    json!({
        "capabilities": {(CORE): {"maxSizeUpload":4096,"maxConcurrentUpload":1,
            "maxSizeRequest":8192,"maxConcurrentRequests":1,"maxCallsInRequest":3,
            "maxObjectsInGet":125,"maxObjectsInSet":125,"collationAlgorithms":[]}, (MAIL):{}},
        "accounts":{"a":{"name":"synthetic","isPersonal":true,"isReadOnly":false,
            "accountCapabilities":{(MAIL):{
                "maxMailboxesPerEmail":null, "maxMailboxDepth":10, "maxSizeMailboxName":255,
                "maxSizeAttachmentsPerEmail":4096, "emailQuerySortOptions":[],
                "mayCreateTopLevelMailbox":false}}}},
        "primaryAccounts":{(MAIL):"a"}, "username":"synthetic", "state":"session",
        "apiUrl":format!("{url}/api"), "downloadUrl":format!("{url}/blob/{{accountId}}/{{blobId}}"),
        "uploadUrl":format!("{url}/upload/{{accountId}}"), "eventSourceUrl":format!("{url}/events")
    })
}

async fn session_with(configure: impl FnOnce(&mut Value)) -> (Client, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let mut session = session_document(&url);
    configure(&mut session);
    let session = session.to_string();
    let connect = Client::new()
        .credentials("synthetic")
        .timeout(Duration::from_secs(3))
        .connect(&url);
    let (_, client) = tokio::join!(
        serve(&listener, "GET /.well-known/jmap", &session, false),
        connect
    );
    (client.unwrap(), listener)
}

async fn batch(
    client: &Client,
    listener: &TcpListener,
    replies: Value,
) -> Vec<TaggedMethodResponse> {
    let mut request = client.build().account_id("a");
    // The default includes capabilities absent from this session.
    assert!(request.using.contains(&URI::Submission));
    request.using = vec![URI::Core, URI::Mail];
    let changes = request.changes_email("before").max_changes(125);
    for ids in [changes.created_reference(), changes.updated_reference()] {
        request
            .get_email()
            .ids_ref(ids)
            .properties([Property::Id, Property::MailboxIds]);
    }
    let body = json!({"sessionState":"session","methodResponses":replies}).to_string();
    let (wire, received) = tokio::join!(serve(listener, "POST /api", &body, false), request.send());
    assert_eq!(wire["using"], json!([CORE, MAIL]));
    let calls = wire["methodCalls"].as_array().unwrap();
    assert_eq!(calls.len(), 3);
    assert_eq!(
        calls[0],
        json!(["Email/changes",{"accountId":"a","sinceState":"before","maxChanges":125},"s0"])
    );
    for (call, (path, id)) in calls[1..]
        .iter()
        .zip([("/created", "s1"), ("/updated", "s2")])
    {
        assert_eq!(call[2], id);
        assert_eq!(call[1]["properties"], json!(["id", "mailboxIds"]));
        assert_eq!(call[0], "Email/get");
        assert_eq!(call[1]["accountId"], "a");
        assert_eq!(
            call[1]["#ids"],
            json!({"resultOf":"s0","name":"Email/changes","path":path})
        );
    }
    received.unwrap().unwrap_method_responses()
}

// Model one atomic page. A partial response must leave even the deletions unapplied.
struct View {
    checkpoint: Checkpoint,
    inbox: BTreeSet<String>,
}

fn merge_get(
    inbox: &mut BTreeSet<String>,
    account: &str,
    reply: TaggedMethodResponse,
    ids: &[String],
    destroyed: &[String],
) -> Option<()> {
    let get = reply.unwrap_get_email().ok()?;
    if get.account_id() != Some(account) || get.list().len() + get.not_found().len() != ids.len() {
        return None;
    }
    let mut missing: BTreeSet<_> = ids.iter().map(String::as_str).collect();
    for id in get.not_found() {
        // RFC 8620 §5.2 permits an ID in both updated and destroyed.
        if !missing.remove(id.as_str()) || !destroyed.contains(id) {
            return None;
        }
    }
    for email in get.list() {
        let id = email.id()?;
        let mailboxes = email.mailbox_ids();
        if !missing.remove(id) || mailboxes.is_empty() || destroyed.iter().any(|dead| dead == id) {
            return None;
        }
        if mailboxes.contains(&"inbox") {
            inbox.insert(id.to_owned());
        } else {
            inbox.remove(id);
        }
    }
    Some(())
}

fn apply(
    current: &View,
    snapshot: &Checkpoint,
    replies: Vec<TaggedMethodResponse>,
) -> Option<View> {
    let [changes, created, updated]: [_; 3] = replies.try_into().ok()?;
    if [changes.call_id(), created.call_id(), updated.call_id()] != ["s0", "s1", "s2"] {
        return None;
    }
    let page = match changes.unwrap_method_response() {
        MethodResponse::Error(e) if e.error() == &MethodErrorType::CannotCalculateChanges => {
            return Some(View {
                checkpoint: current.checkpoint.advance(snapshot, None).ok()?,
                inbox: current.inbox.clone(),
            });
        }
        MethodResponse::ChangesEmail(page) => page,
        _ => return None,
    };
    if page.account_id() != "a"
        || Some(page.old_state()) != snapshot.cursor()
        || page.total_changes() > 125
    {
        return None;
    }
    let mut inbox = current.inbox.clone();
    for (reply, ids) in [(created, page.created()), (updated, page.updated())] {
        merge_get(&mut inbox, "a", reply, ids, page.destroyed())?;
    }
    finish_page(current, snapshot, &page, inbox)
}

fn finish_page(
    current: &View,
    snapshot: &Checkpoint,
    page: &EmailChangesResponse,
    mut inbox: BTreeSet<String>,
) -> Option<View> {
    for id in page.destroyed() {
        inbox.remove(id);
    }
    Some(View {
        checkpoint: current
            .checkpoint
            .advance(snapshot, Some(page.new_state().into()))
            .ok()?,
        inbox,
    })
}

#[tokio::test]
async fn partial_batch_replays_from_original_checkpoint() {
    let (client, listener) = session().await;
    let original = View {
        checkpoint: Checkpoint::restore(Scope { account: 1, id: 7 }, 1, Some("before".into())),
        inbox: BTreeSet::from(["A".into(), "B".into()]),
    };
    let snapshot = &original.checkpoint;
    let complete = json!([
        ["Email/changes",{"accountId":"a","oldState":"before","newState":"page","hasMoreChanges":true,
            "created":["C"],"updated":["B"],"destroyed":["A"]},"s0"],
        ["Email/get",{"accountId":"a","state":"later","list":[{"id":"C","mailboxIds":{"inbox":true}}],"notFound":[]},"s1"],
        ["Email/get",{"accountId":"a","state":"later","list":[{"id":"B","mailboxIds":{"archive":true}}],"notFound":[]},"s2"]
    ]);
    for (pointer, replacement) in [
        ("/2", json!(["error",{"type":"serverFail"},"s2"])),
        (
            "/2/1",
            json!({"accountId":"a","state":"later","list":[],"notFound":["B"]}),
        ),
        ("/0/1/accountId", json!("other")),
        ("/1/1/list/0/mailboxIds", json!({})),
        ("/1/1/accountId", json!("other")),
        ("/0/1/oldState", json!("wrong")),
        ("/2/1/list/0/id", json!("unexpected")),
        ("/2/2", json!("s1")),
    ] {
        let mut broken = complete.clone();
        *broken.pointer_mut(pointer).unwrap() = replacement;
        let replies = batch(&client, &listener, broken).await;
        assert!(apply(&original, snapshot, replies).is_none(), "{pointer}");
    }
    let next = apply(
        &original,
        snapshot,
        batch(&client, &listener, complete.clone()).await,
    )
    .unwrap();
    assert_eq!(next.checkpoint.cursor(), Some("page"));
    assert_eq!(next.inbox, BTreeSet::from(["C".into()]));
    let mut overlap = complete.clone();
    overlap[0][1]["updated"] = json!(["A", "B"]);
    overlap[2][1]["notFound"] = json!(["A"]);
    let replay = apply(
        &original,
        snapshot,
        batch(&client, &listener, overlap).await,
    )
    .unwrap();
    assert_eq!(replay.inbox, next.inbox);
    assert!(replay.checkpoint == next.checkpoint);
    let expired = json!([
        ["error",{"type":"cannotCalculateChanges"},"s0"],
        ["error",{"type":"invalidResultReference"},"s1"],
        ["error",{"type":"invalidResultReference"},"s2"]
    ]);
    assert!(
        apply(
            &next,
            snapshot,
            batch(&client, &listener, expired.clone()).await
        )
        .is_none()
    );
    let reset = apply(
        &original,
        snapshot,
        batch(&client, &listener, expired).await,
    )
    .unwrap();
    assert_eq!(reset.checkpoint.cursor(), None);
    assert_eq!(reset.inbox, original.inbox);
    assert!(apply(&reset, snapshot, batch(&client, &listener, complete).await).is_none());
}

#[tokio::test]
async fn download_buffers_past_local_limit_even_without_content_length() {
    let (client, listener) = session().await;
    const LIMIT: usize = 64 * 1024;
    let body = "x".repeat(LIMIT + 1);
    for chunked in [false, true] {
        let (_, result) = tokio::join!(
            serve(&listener, "GET /blob/a/b", &body, chunked),
            client.download("b")
        );
        assert_eq!(result.unwrap().len(), LIMIT + 1);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Failure {
    Backoff(Duration),
    UnsupportedDelay,
    SessionChanged,
    Unavailable,
    UnexpectedResponse,
    TooLarge,
    Interrupted,
    Write,
    // D24. maxObjectsInGet is missing or zero.
    NoGetLimit,
    // D25. The login is paused, so nothing was sent.
    Waiting,
}

// D25. One login's clock and the earliest time its server accepts another request.
// Every account and request path that uses the login's credentials shares it.
#[derive(Default)]
struct LoginClock {
    now: Cell<Duration>,
    until: Cell<Duration>,
    // Stands in for the login's own record: the wait in milliseconds at the last pause.
    saved: Cell<u64>,
}

impl LoginClock {
    // As in D22, a reload restarts the saved wait in full and never sends early.
    fn restore(now: Duration, saved: u64) -> Self {
        Self {
            now: Cell::new(now),
            until: Cell::new(now.saturating_add(Duration::from_millis(saved))),
            saved: Cell::new(saved),
        }
    }

    fn get(&self) -> Duration {
        self.now.get()
    }

    fn set(&self, now: Duration) {
        self.now.set(now);
    }

    fn paused(&self) -> bool {
        self.get() < self.until.get()
    }

    // Replies can overlap, so a pause only ever grows. A delay this client cannot
    // read has no known end.
    fn pause(&self, delay: Option<Duration>) {
        let until = delay
            .and_then(|delay| self.get().checked_add(delay))
            .unwrap_or(Duration::MAX);
        self.until.set(self.until.get().max(until));
        self.saved.set(wait_ms(self.until.get(), self.get()));
    }
}

// Round up so that reloading never shortens the wait.
fn wait_ms(at: Duration, now: Duration) -> u64 {
    u64::try_from(at.saturating_sub(now).as_nanos().div_ceil(1_000_000)).unwrap_or(u64::MAX)
}

// D25. The only way out for JMAP calls and rediscovery, so no path can skip the pause.
async fn send(
    clock: &LoginClock,
    request: reqwest::RequestBuilder,
) -> Result<reqwest::Response, Failure> {
    if clock.paused() {
        return Err(Failure::Waiting);
    }
    // A pause that ended must not start again in full at the next unlock.
    clock.saved.set(0);
    let response = request.send().await.map_err(|_| Failure::Interrupted)?;
    if !matches!(
        response.status(),
        reqwest::StatusCode::TOO_MANY_REQUESTS | reqwest::StatusCode::SERVICE_UNAVAILABLE
    ) {
        return Ok(response);
    }
    let delay = retry_after(response.headers());
    clock.pause(delay.as_ref().ok().copied());
    Err(Failure::Backoff(delay?))
}

// Only hand back the private sink after clean EOF. The limit covers body bytes.
async fn bounded<W: tokio::io::AsyncWrite + Unpin>(
    mut response: reqwest::Response,
    limit: usize,
    mut stage: W,
) -> Result<(W, usize), Failure> {
    if response.status() != reqwest::StatusCode::OK
        || response
            .headers()
            .contains_key(reqwest::header::CONTENT_ENCODING)
    {
        return Err(Failure::UnexpectedResponse);
    }
    match response.content_length() {
        Some(len) if len > limit as u64 => return Err(Failure::TooLarge),
        // On HTTP/1 a close alone cannot distinguish completion from a broken connection.
        None if response.version() != reqwest::Version::HTTP_2
            && !response
                .headers()
                .get(reqwest::header::TRANSFER_ENCODING)
                .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"chunked")) =>
        {
            return Err(Failure::UnexpectedResponse);
        }
        _ => {}
    }
    let mut received = 0;
    while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Interrupted)? {
        if chunk.len() > limit - received {
            return Err(Failure::TooLarge);
        }
        stage.write_all(&chunk).await.map_err(|_| Failure::Write)?;
        received += chunk.len();
    }
    stage.flush().await.map_err(|_| Failure::Write)?;
    Ok((stage, received))
}

fn transport() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap()
}

#[tokio::test]
async fn blob_stops_before_oversized_body_finishes() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = transport();
    let url = format!("http://{}/blob/a/b", listener.local_addr().unwrap());
    const LIMIT: usize = 64 * 1024;
    let chunk = format!("{LIMIT:x}\r\n{}\r\n", "x".repeat(LIMIT));
    let chunked = format!("Transfer-Encoding: chunked\r\n\r\n{chunk}");
    for (wire, wait, expected) in [
        (format!("{chunked}0\r\n\r\n"), false, Ok(LIMIT)),
        (
            format!("Content-Length: {}\r\n\r\n", LIMIT + 1),
            true,
            Err(Failure::TooLarge),
        ),
        (format!("{chunked}1\r\ny\r\n"), true, Err(Failure::TooLarge)),
        (
            "Content-Length: 12\r\n\r\nshort".into(),
            false,
            Err(Failure::Interrupted),
        ),
        (chunked, false, Err(Failure::Interrupted)),
        (
            "\r\nambiguous".into(),
            false,
            Err(Failure::UnexpectedResponse),
        ),
        (
            "Content-Encoding: gzip\r\nContent-Length: 1\r\n\r\nx".into(),
            false,
            Err(Failure::UnexpectedResponse),
        ),
    ] {
        let read = async {
            let response = client.get(&url).send().await.unwrap();
            bounded(response, LIMIT, tokio::io::sink())
                .await
                .map(|(_, n)| n)
        };
        let (_, outcome) = tokio::join!(serve_wire(&listener, "GET /blob/a/b", &wire, wait), read);
        assert_eq!(outcome, expected);
    }
}

#[tokio::test]
async fn failed_staging_stops_the_download() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/blob/a/b", listener.local_addr().unwrap());
    let read = async {
        let response = transport().get(url).send().await.unwrap();
        let (stage, consumer) = tokio::io::duplex(1);
        drop(consumer);
        bounded(response, 12, stage).await
    };
    let (_, result) = tokio::join!(
        serve_wire(
            &listener,
            "GET /blob/a/b",
            "Content-Length: 12\r\n\r\npartial",
            true
        ),
        read
    );
    assert!(matches!(result, Err(Failure::Write)));
}

#[tokio::test]
async fn json_requires_complete_bounded_body_before_decoding() {
    use jmap_client::core::response::Response;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = transport();
    let url = format!("http://{}/api", listener.local_addr().unwrap());
    let body = json!({"sessionState":"session","methodResponses":[["Core/echo",{"ok":true},"s0"]]})
        .to_string();
    let prefix = format!(
        "Transfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n",
        body.len()
    );
    for (end, expected) in [
        ("0\r\n\r\n", Ok(())),
        ("1\r\n \r\n0\r\n\r\n", Err(Failure::TooLarge)),
        ("", Err(Failure::Interrupted)),
    ] {
        let wire = format!("{prefix}{end}");
        let read = async {
            let response = client
                .post(&url)
                .header("Content-Type", "application/json")
                .body(
                    json!({"using":[CORE],"methodCalls":[["Core/echo",{"ok":true},"s0"]]})
                        .to_string(),
                )
                .send()
                .await
                .unwrap();
            let (bytes, _) = bounded(response, body.len(), Vec::new()).await?;
            let decoded: Response<TaggedMethodResponse> =
                serde_json::from_slice(&bytes).map_err(|_| Failure::UnexpectedResponse)?;
            assert_eq!(decoded.method_responses()[0].call_id(), "s0");
            Ok(())
        };
        let (_, outcome) = tokio::join!(serve_wire(&listener, "POST /api", &wire, false), read);
        assert_eq!(outcome, expected);
    }
}

// D17 fallback for servers that cannot fit D15's three calls in a request.
async fn single(
    clock: &LoginClock,
    http: &reqwest::Client,
    session: &Session,
    mut request: jmap_client::core::request::Request<'_>,
) -> Result<TaggedMethodResponse, Failure> {
    request.using = vec![URI::Core, URI::Mail];
    let bytes = serde_json::to_vec(&request).map_err(|_| Failure::UnexpectedResponse)?;
    if request.method_calls.len() != 1 {
        return Err(Failure::Unavailable);
    }
    let (reply, changed) = exchange(clock, http, session, bytes).await?;
    if changed {
        return Err(Failure::SessionChanged);
    }
    Ok(reply)
}

// The value of a header sent at most once.
fn only(
    headers: &reqwest::header::HeaderMap,
    name: reqwest::header::HeaderName,
) -> Result<Option<&str>, Failure> {
    let mut values = headers.get_all(name).iter();
    let value = values.next().map(|value| value.to_str()).transpose();
    match (value, values.next()) {
        (Ok(value), None) => Ok(value),
        _ => Err(Failure::UnsupportedDelay),
    }
}

fn retry_after(headers: &reqwest::header::HeaderMap) -> Result<Duration, Failure> {
    let Some(value) = only(headers, reqwest::header::RETRY_AFTER)? else {
        return Ok(Duration::ZERO);
    };
    if value.bytes().all(|b| b.is_ascii_digit()) {
        return value
            .parse()
            .map(Duration::from_secs)
            .map_err(|_| Failure::UnsupportedDelay);
    }
    // D26. Both dates come from the server, so a wrong local clock cannot shorten the wait.
    // Without its Date there is nothing safe to measure from.
    let date = |value| httpdate::parse_http_date(value).map_err(|_| Failure::UnsupportedDelay);
    let sent = only(headers, reqwest::header::DATE)?.ok_or(Failure::UnsupportedDelay)?;
    // A date that has already passed asks for no wait.
    Ok(date(value)?.duration_since(date(sent)?).unwrap_or_default())
}

// A valid write receipt can still settle an intent when session metadata changes.
async fn exchange(
    clock: &LoginClock,
    http: &reqwest::Client,
    session: &Session,
    bytes: Vec<u8>,
) -> Result<(TaggedMethodResponse, bool), Failure> {
    let core = session.core_capabilities().ok_or(Failure::Unavailable)?;
    if core.max_calls_in_request() == 0
        || core.max_concurrent_requests() == 0
        || bytes.len() > core.max_size_request()
    {
        return Err(Failure::Unavailable);
    }
    let request = http
        .post(session.api_url())
        .header("Content-Type", "application/json")
        .body(bytes);
    let response = send(clock, request).await?;
    let (body, _) = bounded(response, 1024 * 1024, Vec::new()).await?;
    let decoded: jmap_client::core::response::Response<TaggedMethodResponse> =
        serde_json::from_slice(&body).map_err(|_| Failure::UnexpectedResponse)?;
    let changed = decoded.session_state() != session.state();
    let [reply]: [_; 1] = decoded
        .unwrap_method_responses()
        .try_into()
        .map_err(|_| Failure::UnexpectedResponse)?;
    if reply.call_id() != "s0" {
        return Err(Failure::UnexpectedResponse);
    }
    Ok((reply, changed))
}

async fn split_page(
    clock: &LoginClock,
    client: &Client,
    session: &Session,
    current: &View,
) -> Result<View, Failure> {
    // Saved local bindings in this fixture. Missing accounts never fall back to a primary.
    let account = match current.checkpoint.scope().account {
        1 => "a",
        2 => "shared",
        _ => return Err(Failure::Unavailable),
    };
    if !session.has_capability(MAIL)
        || session
            .account(account)
            .and_then(|a| a.capability(MAIL))
            .is_none()
    {
        return Err(Failure::Unavailable);
    }
    let limit = session
        .core_capabilities()
        .ok_or(Failure::Unavailable)?
        .max_objects_in_get()
        .min(125);
    if limit == 0 {
        return Err(Failure::Unavailable);
    }
    let http = transport();
    let mut request = client.build().account_id(account);
    let before = current.checkpoint.cursor().ok_or(Failure::Unavailable)?;
    request.changes_email(before).max_changes(limit);
    let page = single(clock, &http, session, request)
        .await?
        .unwrap_changes_email()
        .map_err(|_| Failure::UnexpectedResponse)?;
    if page.account_id() != account || page.old_state() != before || page.total_changes() > limit {
        return Err(Failure::UnexpectedResponse);
    }
    let mut inbox = current.inbox.clone();
    let mut ids = page.created().to_vec();
    ids.extend_from_slice(page.updated());
    ids.sort_unstable();
    ids.dedup();
    if !ids.is_empty() {
        let mut get = client.build().account_id(account);
        get.get_email()
            .ids(&ids)
            .properties([Property::Id, Property::MailboxIds]);
        let reply = single(clock, &http, session, get).await?;
        merge_get(&mut inbox, account, reply, &ids, page.destroyed())
            .ok_or(Failure::UnexpectedResponse)?;
    }
    finish_page(current, &current.checkpoint, &page, inbox).ok_or(Failure::UnexpectedResponse)
}

fn shared_view() -> View {
    View {
        checkpoint: Checkpoint::restore(Scope { account: 2, id: 7 }, 1, Some("before".into())),
        inbox: BTreeSet::from(["B".into()]),
    }
}

fn small_server(session: &mut Value) {
    session["accounts"]["shared"] = session["accounts"]["a"].clone();
    session["accounts"]["shared"]["isPersonal"] = json!(false);
    session["accounts"]["shared"]["isReadOnly"] = json!(true);
    session["accounts"]["shared"]["accountCapabilities"][MAIL]["maxMailboxDepth"] = Value::Null;
    session["capabilities"][CORE]["maxCallsInRequest"] = json!(1);
    session["capabilities"][CORE]["maxObjectsInGet"] = json!(2);
    session["capabilities"][CORE]["maxSizeRequest"] = json!(256);
}

#[tokio::test]
async fn shared_mail_uses_its_own_account_on_both_requests() {
    use jmap_client::core::session::Capabilities;
    let clock = LoginClock::default();
    let (client, listener) = session_with(small_server).await;
    assert_eq!(client.default_account_id(), "a");
    // A valid null maxMailboxDepth loses typed mail details in 0.4.5.
    let session = client.session();
    assert!(matches!(
        session.account("a").unwrap().capability(MAIL),
        Some(Capabilities::Mail(_))
    ));
    assert!(matches!(
        session.account("shared").unwrap().capability(MAIL),
        Some(Capabilities::Empty(_))
    ));
    let current = shared_view();
    for source in ["a", "shared"] {
        let server = async {
            for (method, result) in [
                (
                    "Email/changes",
                    json!({"accountId":"shared","oldState":"before","newState":"page",
                    "hasMoreChanges":true,"created":["A"],"updated":["B"],"destroyed":[]}),
                ),
                (
                    "Email/get",
                    json!({"accountId":source,"state":"later","notFound":[],"list":[
                    {"id":"A","mailboxIds":{"inbox":true}},{"id":"B","mailboxIds":{"archive":true}}]}),
                ),
            ] {
                let reply =
                    json!({"sessionState":"session","methodResponses":[[method,result,"s0"]]})
                        .to_string();
                let wire = serve(&listener, "POST /api", &reply, false).await;
                assert_eq!(wire["using"], json!([CORE, MAIL]));
                assert!(serde_json::to_vec(&wire).unwrap().len() <= 256);
                assert_eq!(wire["methodCalls"].as_array().unwrap().len(), 1);
                let call = &wire["methodCalls"][0];
                assert_eq!(call[0], method);
                assert_eq!(call[1]["accountId"], "shared");
                if method == "Email/changes" {
                    assert_eq!(call[1]["maxChanges"], 2);
                    assert_eq!(call[1]["sinceState"], "before");
                } else {
                    assert_eq!(call[1]["ids"], json!(["A", "B"]));
                }
            }
        };
        let (_, result) = tokio::join!(server, split_page(&clock, &client, &session, &current));
        if source == "a" {
            assert!(matches!(result, Err(Failure::UnexpectedResponse)));
        } else {
            let next = result.unwrap();
            assert_eq!(next.inbox, BTreeSet::from(["A".into()]));
            assert_eq!(next.checkpoint.cursor(), Some("page"));
            assert_eq!(next.checkpoint.scope(), current.checkpoint.scope());
        }
    }
}

#[tokio::test]
async fn unavailable_mail_or_impossible_limits_send_no_request() {
    let clock = LoginClock::default();
    let current = shared_view();
    for key in [
        "account",
        "mail",
        "accountMail",
        "core",
        "maxObjectsInGet",
        "maxCallsInRequest",
        "maxSizeRequest",
        "maxConcurrentRequests",
    ] {
        let (client, listener) = session_with(|s| {
            small_server(s);
            match key {
                "account" => {
                    s["accounts"].as_object_mut().unwrap().remove("shared");
                }
                "mail" => {
                    s["capabilities"].as_object_mut().unwrap().remove(MAIL);
                }
                "accountMail" => s["accounts"]["shared"]["accountCapabilities"] = json!({}),
                "core" => {
                    s["capabilities"].as_object_mut().unwrap().remove(CORE);
                }
                "maxSizeRequest" => s["capabilities"][CORE][key] = json!(1),
                _ => s["capabilities"][CORE][key] = json!(0),
            }
        })
        .await;
        let session = client.session();
        tokio::select! {
            biased;
            _ = listener.accept() => panic!("unexpected request for {key}"),
            result = split_page(&clock, &client, &session, &current) => assert!(matches!(result, Err(Failure::Unavailable)), "{key}"),
        }
    }
}

#[tokio::test]
async fn invalid_changes_never_trigger_a_followup_get() {
    let clock = LoginClock::default();
    let (client, listener) = session_with(small_server).await;
    let current = shared_view();
    for (path, bad, expected) in [
        ("/sessionState", json!("changed"), Failure::SessionChanged),
        (
            "/methodResponses/0/1/accountId",
            json!("a"),
            Failure::UnexpectedResponse,
        ),
        (
            "/methodResponses/0/1/created",
            json!(["A", "B", "C"]),
            Failure::UnexpectedResponse,
        ),
    ] {
        let mut reply = json!({"sessionState":"session","methodResponses":[["Email/changes",{
            "accountId":"shared","oldState":"before","newState":"page","hasMoreChanges":false,
            "created":["A"],"updated":[],"destroyed":[]},"s0"]]});
        *reply.pointer_mut(path).unwrap() = bad;
        let server = async {
            serve(&listener, "POST /api", &reply.to_string(), false).await;
            listener.accept().await.unwrap();
        };
        let session = client.session();
        tokio::select! {
            biased;
            _ = server => panic!("unexpected followup for {path}"),
            result = split_page(&clock, &client, &session, &current) => assert_eq!(result.err(), Some(expected), "{path}"),
        }
    }
}

// D18 retries only a read and only once. Keep discovery separate from the client's cached URLs.
async fn recover_page(
    clock: &LoginClock,
    client: &Client,
    session: &mut Session,
    current: &View,
) -> Result<View, Failure> {
    match split_page(clock, client, session, current).await {
        Err(Failure::SessionChanged) => {}
        result => return result,
    }
    let response = send(clock, transport().get(client.session_url())).await?;
    let (bytes, _) = bounded(response, 1024 * 1024, Vec::new()).await?;
    let fresh: Session = serde_json::from_slice(&bytes).map_err(|_| Failure::UnexpectedResponse)?;
    if fresh.state() == session.state()
        || fresh.api_url() != session.api_url()
        || fresh.username() != session.username()
    {
        return Err(Failure::UnexpectedResponse);
    }
    *session = fresh;
    split_page(clock, client, session, current).await
}

async fn changes_reply(listener: &TcpListener, state: &str, limit: usize, id: &str) {
    let body = json!({"sessionState":state,"methodResponses":[["Email/changes",{
        "accountId":"shared","oldState":"before","newState":id,"hasMoreChanges":false,
        "created":[id],"updated":[],"destroyed":[]},"s0"]]})
    .to_string();
    let wire = serve(listener, "POST /api", &body, false).await;
    assert_eq!(
        wire["methodCalls"],
        json!([["Email/changes",
        {"accountId":"shared","sinceState":"before","maxChanges":limit},"s0"]])
    );
}

async fn get_reply(listener: &TcpListener, id: &str) {
    let body = json!({"sessionState":"fresh","methodResponses":[["Email/get",{
        "accountId":"shared","state":"later","list":[{"id":id,"mailboxIds":{"inbox":true}}],
        "notFound":[]},"s0"]]})
    .to_string();
    let wire = serve(listener, "POST /api", &body, false).await;
    let call = &wire["methodCalls"][0];
    assert_eq!(call[0], "Email/get");
    assert_eq!(call[1]["accountId"], "shared");
    assert_eq!(call[1]["ids"], json!([id]));
}

fn refreshed_document(listener: &TcpListener) -> Value {
    let mut doc = session_document(&format!("http://{}", listener.local_addr().unwrap()));
    small_server(&mut doc);
    doc["state"] = json!("fresh");
    doc["capabilities"][CORE]["maxObjectsInGet"] = json!(1);
    doc
}

#[tokio::test]
async fn changed_session_during_get_restarts_from_the_original_cursor() {
    let clock = LoginClock::default();
    let (client, listener) = session_with(small_server).await;
    let mut session = (*client.session()).clone();
    let current = shared_view();
    let server = async {
        changes_reply(&listener, "session", 2, "discarded").await;
        get_reply(&listener, "discarded").await;
        let fresh = refreshed_document(&listener).to_string();
        serve(&listener, "GET /.well-known/jmap", &fresh, true).await;
        changes_reply(&listener, "fresh", 1, "kept").await;
        get_reply(&listener, "kept").await;
    };
    let (_, result) = tokio::join!(
        server,
        recover_page(&clock, &client, &mut session, &current)
    );
    let next = result.unwrap();
    assert_eq!(next.inbox, BTreeSet::from(["B".into(), "kept".into()]));
    assert_eq!(next.checkpoint.cursor(), Some("kept"));
    assert_eq!(
        next.checkpoint.revision(),
        current.checkpoint.revision() + 1
    );
    assert_eq!(session.state(), "fresh");
}

#[tokio::test]
async fn rediscovery_rechecks_access_and_stops_after_one_replay() {
    let clock = LoginClock::default();
    let (client, listener) = session_with(small_server).await;
    let current = shared_view();
    for (case, expected) in [
        ("removed", Failure::Unavailable),
        ("revoked", Failure::Unavailable),
        ("tooSmall", Failure::Unavailable),
        ("endpoint", Failure::UnexpectedResponse),
        ("identity", Failure::UnexpectedResponse),
        ("unchanged", Failure::UnexpectedResponse),
        ("oversized", Failure::TooLarge),
        ("truncated", Failure::Interrupted),
        ("changedAgain", Failure::SessionChanged),
    ] {
        let mut session = (*client.session()).clone();
        let server = async {
            changes_reply(&listener, "fresh", 2, "discarded").await;
            let mut doc = refreshed_document(&listener);
            match case {
                "removed" => {
                    doc["accounts"].as_object_mut().unwrap().remove("shared");
                }
                "revoked" => doc["accounts"]["shared"]["accountCapabilities"] = json!({}),
                "tooSmall" => doc["capabilities"][CORE]["maxSizeRequest"] = json!(1),
                "endpoint" => {
                    doc["apiUrl"] =
                        json!(format!("http://{}/other", listener.local_addr().unwrap()))
                }
                "identity" => doc["username"] = json!("other"),
                "unchanged" => doc["state"] = json!("session"),
                "oversized" | "truncated" => {
                    let length = if case == "oversized" {
                        1024 * 1024 + 1
                    } else {
                        256
                    };
                    let wire = format!("Content-Length: {length}\r\n\r\n{{");
                    serve_wire(&listener, "GET /.well-known/jmap", &wire, false).await;
                    return;
                }
                "changedAgain" => {}
                _ => unreachable!(),
            }
            serve(&listener, "GET /.well-known/jmap", &doc.to_string(), false).await;
            if case == "changedAgain" {
                changes_reply(&listener, "newer", 1, "alsoDiscarded").await;
            }
        };
        let (_, result) = tokio::join!(
            server,
            recover_page(&clock, &client, &mut session, &current)
        );
        assert_eq!(result.err(), Some(expected), "{case}");
    }
}
