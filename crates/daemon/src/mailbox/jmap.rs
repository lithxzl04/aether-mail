//! JMAP Mail over TLS with a password or an access token (ADR-0011). One Email state per
//! account, with mailbox membership in Marks. See ADR-0009 and trials D15–27.
use super::{
    ANSWER_LIMIT, ARCHIVE, Batch, Body, CALL_LIMIT, Coverage, Envelope, Failure, File, Goal, Item,
    Mailbox, Marks, Move, Mutation, PAGE_BYTES, PIECE, Parts, Piece, Place, Position, Refusal,
    Written, label, recognize, sender, target,
    text::{self, ATTACHMENTS},
};
use crate::{
    tls::{self, CONNECT_LIMIT},
    writing::{Letterhead, Person},
};
use Failure::{AccessLost, Expired, Interrupted, LoginRefused, Paused, Protocol, Untrusted};
use aether_storage::{Attachment, Server};
use reqwest::{Client, RequestBuilder, Response, Url, header, redirect, retry};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    mem,
    ops::Deref,
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::time::timeout;
use tokio_rustls::rustls::ClientConfig;
use zeroize::Zeroizing;

mod events;
pub mod submission;
const SUBMISSION: &str = "urn:ietf:params:jmap:submission";
const CORE: &str = "urn:ietf:params:jmap:core";
const MAIL: &str = "urn:ietf:params:jmap:mail";
/// Gives files in pieces (RFC 9404).
const BLOB: &str = "urn:ietf:params:jmap:blob";
/// Where Fastmail keeps files. Its accounts may send the login there (ADR-0023).
const FASTMAIL: &str = "fastmail.com";
const FASTMAIL_FILES: &str = "fastmailusercontent.com";
// Even a server cycling through distinct anchors must eventually yield to the driver.
pub(super) const PAGES_PER_ROUND: usize = 256;
/// Longest answer. Some letters of a message take six bytes.
pub(super) const REPLY: usize = 4 << 20;
const REDIRECTS: usize = 3;
/// How often a removal is tried while something else changes the account.
const TRIES: usize = 3;
/// Mailboxes around another one that its name shows.
const DEPTH: usize = 10;
/// How long the names of the mailboxes hold, unless a message is in one without a name. Asking
/// in every round would double the requests of an idle account.
const NAMES: Duration = Duration::from_secs(10 * 60);
/// Bound on a file that comes as one answer. The caller reads it bit by bit.
const DOWNLOAD: Duration = Duration::from_secs(24 * 60 * 60);

type Result<T> = std::result::Result<T, Failure>;

pub struct Jmap {
    tls: Arc<ClientConfig>,
    login: Arc<Login>,
    session: Option<Session>,
    pages_left: usize,
    failure: Option<Failure>,
    /// The mailboxes that have a name, and when the server was asked.
    places: Vec<Place>,
    asked: Option<Instant>,
    /// Where the last page ended, so an event about that is no news.
    state: Option<String>,
}

/// Every request needs it.
struct Login {
    server: Server,
    secret: Zeroizing<String>,
    /// `secret` is an access token.
    token: bool,
}

struct Session {
    http: Client,
    login: Arc<Login>,
    /// The address made from the account's settings. It decides where the login may go.
    home: Url,
    /// Where the session was found. Relative addresses start here.
    base: Url,
    api: Url,
    account: String,
    state: String,
    stale: bool,
    /// Kept from the last round. A connection that died while the computer slept gives no
    /// other sign than silence.
    idle: bool,
    max_get: usize,
    max_request: usize,
    writable: bool,
    upload: Option<(String, u64)>,
    /// The server has `Blob/get`.
    blobs: bool,
    /// The address for downloads, with gaps to fill in.
    download: Option<String>,
    running: Option<Download>,
    /// Where the server tells about changes, until it refuses.
    events: Option<Url>,
    open: Option<events::Events>,
}

/// A file that comes as one answer, because the server has no `Blob/get`.
struct Download {
    blob: String,
    response: Response,
    /// What was read and not handed out, and where that starts in the file.
    held: Vec<u8>,
    at: u64,
    used: Instant,
}

fn id(s: &str) -> bool {
    (1..=255).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn keyword(s: &str) -> bool {
    (1..=255).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_graphic() && !b.is_ascii_uppercase() && !b"(){]%*\"\\".contains(&b))
}

fn string(value: &Value) -> Result<&str> {
    value.as_str().ok_or(Protocol)
}

fn ids(value: &Value, limit: usize) -> Result<Vec<&str>> {
    let list = value
        .as_array()
        .filter(|l| l.len() <= limit)
        .ok_or(Protocol)?;
    let mut seen = BTreeSet::new();
    list.iter()
        .map(|v| {
            let key = string(v)?;
            (id(key) && seen.insert(key)).then_some(key).ok_or(Protocol)
        })
        .collect()
}

fn marks(email: &Value) -> Result<Marks> {
    let names = |field: &str, valid: fn(&str) -> bool| -> Result<BTreeSet<String>> {
        let map = email[field].as_object().ok_or(Protocol)?;
        if map.iter().any(|(key, value)| !valid(key) || value != true) {
            return Err(Protocol);
        }
        Ok(map.keys().cloned().collect())
    };
    let mailboxes = names("mailboxIds", id)?;
    if mailboxes.is_empty() {
        return Err(Protocol);
    }
    Ok(Marks {
        mailboxes,
        flags: names("keywords", keyword)?,
    })
}

/// An unreadable address is left out, because the message counts without it.
fn from(from: &Value) -> String {
    let addresses = from.as_array().into_iter().flatten();
    sender(
        addresses
            .filter_map(|one| Some((one["name"].as_str().unwrap_or(""), one["email"].as_str()?))),
    )
}

/// Three numbers of exactly these widths.
fn numbers(text: &str, by: char, widths: [usize; 3]) -> Option<[i64; 3]> {
    let mut parts = text.split(by);
    let mut found = [0; 3];
    for (number, width) in found.iter_mut().zip(widths) {
        let digits = |part: &&str| part.len() == width && part.bytes().all(|b| b.is_ascii_digit());
        *number = parts.next().filter(digits)?.parse().ok()?;
    }
    parts.next().is_none().then_some(found)
}

/// The seconds since 1970 of a UTCDate (RFC 8620 §1.4), such as `2014-10-30T06:12:00Z`.
pub(super) fn unix(date: &str) -> Option<i64> {
    let (day, time) = date.strip_suffix('Z')?.split_once('T')?;
    // Fractions of a second do not matter.
    let time = time.split_once('.').map_or(time, |(whole, _)| whole);
    let [year, month, day] = numbers(day, '-', [4, 2, 2])?;
    let [hour, minute, second] = numbers(time, ':', [2, 2, 2])?;
    let real = (1..=12).contains(&month) && (1..=31).contains(&day);
    // 60 is a leap second.
    if !real || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    // Years start in March here, so that a leap day is the last day of its year.
    let (year, month) = match month {
        1 | 2 => (year - 1, month + 9),
        _ => (year, month - 3),
    };
    let leaps = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
    let days = year * 365 + leaps + (month * 153 + 2) / 5 + day - 1 - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// The mailboxes of a `Mailbox/get` reply. One without a usable ID or name is left out.
/// One inside another gets a path as its name.
fn places(reply: &Value) -> Vec<Place> {
    let list = reply["list"].as_array().into_iter().flatten();
    let known = list.clone();
    let known = known.filter_map(|mailbox| Some((mailbox["id"].as_str()?, mailbox)));
    let known: HashMap<_, _> = known.collect();
    let place = |mailbox: &Value| {
        let remote = mailbox["id"].as_str().filter(|key| id(key))?;
        let name = mailbox["name"].as_str()?;
        let (mut path, mut inner) = (name.to_owned(), mailbox);
        // Bounded, because a server could name a circle.
        for _ in 0..DEPTH {
            let outer = inner["parentId"].as_str().and_then(|key| known.get(key));
            let Some(outer) = outer else {
                break;
            };
            path = format!("{}/{path}", outer["name"].as_str().unwrap_or("?"));
            inner = outer;
        }
        let place = Place {
            remote: remote.to_owned(),
            name: label(&path),
            role: mailbox["role"].as_str().map(label),
        };
        let top = mailbox["parentId"].is_null();
        Some((top.then(|| name.to_owned()), place))
    };
    recognize(list.filter_map(place).collect())
}

/// A header that must not be ambiguous.
fn one(headers: &header::HeaderMap, name: header::HeaderName) -> Option<&str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

// D26. Measure both dates on the server clock.
fn retry_after(headers: &header::HeaderMap) -> Option<Duration> {
    if !headers.contains_key(header::RETRY_AFTER) {
        return Some(Duration::ZERO);
    }
    let value = one(headers, header::RETRY_AFTER)?;
    if value.bytes().all(|b| b.is_ascii_digit()) {
        let wait = Duration::from_secs(value.parse().ok()?);
        return (wait.as_millis() <= i64::MAX as u128).then_some(wait);
    }
    let sent = httpdate::parse_http_date(one(headers, header::DATE)?).ok()?;
    let until = httpdate::parse_http_date(value).ok()?;
    Some(until.duration_since(sent).unwrap_or_default())
}

async fn send(request: RequestBuilder) -> Result<Response> {
    let sent = request.send().await;
    sent.map_err(|error| match tls::untrusted(&error) {
        true => Untrusted,
        false => Interrupted,
    })
}

/// Sends a request that is short itself, so a long silence can only be the server or the network.
async fn ask(request: RequestBuilder) -> Result<Response> {
    let answer = timeout(ANSWER_LIMIT, send(request)).await;
    answer.map_err(|_| Interrupted)?
}

/// The next part of an answer that has begun.
async fn more(response: &mut Response) -> Result<Option<impl Deref<Target = [u8]>>> {
    let chunk = timeout(ANSWER_LIMIT, response.chunk()).await;
    chunk.map_err(|_| Interrupted)?.map_err(|_| Interrupted)
}

async fn exchange(request: RequestBuilder) -> Result<Value> {
    decode(send(request).await?).await
}

fn check(response: &Response) -> Result<()> {
    match response.status().as_u16() {
        200 => Ok(()),
        401 => Err(LoginRefused),
        403 => Err(AccessLost),
        429 | 503 => Err(Paused(retry_after(response.headers()))),
        500..=599 => Err(Interrupted),
        _ => Err(Protocol),
    }
}

async fn decode(mut response: Response) -> Result<Value> {
    check(&response)?;
    let headers = response.headers();
    if headers.contains_key(header::CONTENT_ENCODING)
        || response
            .content_length()
            .is_some_and(|len| len > REPLY as u64)
        || (response.content_length().is_none() && !headers.contains_key(header::TRANSFER_ENCODING))
    {
        return Err(Protocol);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = more(&mut response).await? {
        if chunk.len() > REPLY - bytes.len() {
            return Err(Protocol);
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| Protocol)
}

impl Jmap {
    /// Opens no connection. `token` says that the secret is an access token.
    pub fn new(
        tls: Arc<ClientConfig>,
        server: Server,
        secret: Zeroizing<String>,
        token: bool,
    ) -> Self {
        Self {
            tls,
            login: Arc::new(Login {
                server,
                secret,
                token,
            }),
            session: None,
            pages_left: PAGES_PER_ROUND,
            failure: None,
            places: Vec::new(),
            asked: None,
            state: None,
        }
    }

    /// The same login for sending. It keeps no session between two messages.
    pub fn sender(&self) -> Self {
        Self {
            tls: self.tls.clone(),
            login: self.login.clone(),
            session: None,
            pages_left: PAGES_PER_ROUND,
            failure: None,
            places: Vec::new(),
            asked: None,
            state: None,
        }
    }

    async fn connect(&mut self) -> Result<&mut Session> {
        if self.session.as_ref().is_none_or(|s| s.stale) {
            self.session = Some(Session::discover(&self.tls, &self.login).await?);
        }
        self.session.as_mut().ok_or(Interrupted)
    }

    /// A change lost in a dead connection may have happened, and finding out costs checks. So it
    /// never goes first on an old one.
    async fn enter_to_write(&mut self, folder: &str) -> Result<&mut Session> {
        if self.session.as_ref().is_some_and(|s| s.idle) {
            self.session = None;
        }
        self.enter(folder).await
    }

    /// The mailboxes with a role that a move takes a message out of. Empty if the names are not
    /// known, because every account has an inbox.
    fn leaving(&self, to: Goal) -> Vec<String> {
        let marked = self.places.iter().filter(|place| place.role.is_some());
        let left = marked.filter(|place| to.leaves(place.role.as_deref()));
        left.map(|place| place.remote.clone()).collect()
    }

    async fn enter(&mut self, folder: &str) -> Result<&mut Session> {
        let session = self.connect().await?;
        // The login may have another account by now.
        (session.account == folder)
            .then_some(session)
            .ok_or(AccessLost)
    }
}

impl Login {
    fn sign(&self, request: RequestBuilder) -> RequestBuilder {
        // The library does not wipe the header it makes.
        match self.token {
            true => request.bearer_auth(self.secret.as_str()),
            false => request.basic_auth(&self.server.user, Some(self.secret.as_str())),
        }
    }
}

/// An address from the server, if the login may go there: by HTTPS to the account's host or a
/// subdomain of it, on the account's port.
pub(super) fn endpoint(home: &Url, base: &Url, value: &str) -> Result<Url> {
    let url = base.join(value).map_err(|_| Protocol)?;
    // An IP address is not a domain, so it has no subdomains.
    let below = home.domain().zip(url.domain()).is_some_and(|(home, host)| {
        host.strip_suffix(home)
            .is_some_and(|start| start.ends_with('.'))
    });
    if url.scheme() != "https"
        || !(below || url.host_str() == home.host_str())
        || url.port_or_known_default() != home.port_or_known_default()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(Protocol);
    }
    Ok(url)
}

/// The same for a download, which Fastmail has on a domain of its own.
pub(super) fn download(home: &Url, base: &Url, value: &str) -> Result<Url> {
    let url = base.join(value).map_err(|_| Protocol)?;
    let within = |url: &Url, domain: &str| {
        let start = url.domain().and_then(|host| host.strip_suffix(domain));
        start.is_some_and(|start| start.is_empty() || start.ends_with('.'))
    };
    if within(home, FASTMAIL) && within(&url, FASTMAIL_FILES) {
        let files = Url::parse(&format!("https://{FASTMAIL_FILES}")).map_err(|_| Protocol)?;
        return endpoint(&files, &files, value);
    }
    endpoint(home, base, value)
}

impl Session {
    async fn discover(tls: &Arc<ClientConfig>, login: &Arc<Login>) -> Result<Self> {
        // Unlike IMAP and SMTP, all addresses of the host share the limit for connecting.
        let http = Client::builder()
            .tls_backend_preconfigured(ClientConfig::clone(tls))
            .https_only(true)
            .redirect(redirect::Policy::none())
            .no_proxy()
            .retry(retry::never())
            .connect_timeout(CONNECT_LIMIT)
            .timeout(CALL_LIMIT)
            .build()
            .map_err(|_| Interrupted)?;
        let Server { host, port, .. } = &login.server;
        let home =
            Url::parse(&format!("https://{host}:{port}/.well-known/jmap")).map_err(|_| Protocol)?;
        let mut base = home.clone();
        let mut redirects = 0;
        let doc = loop {
            let response = ask(login.sign(http.get(base.clone()))).await?;
            if !response.status().is_redirection() {
                break decode(response).await?;
            }
            redirects += 1;
            if redirects > REDIRECTS {
                return Err(Protocol);
            }
            let next = one(response.headers(), header::LOCATION).ok_or(Protocol)?;
            base = endpoint(&home, &base, next)?;
        };
        let api = endpoint(&home, &base, string(&doc["apiUrl"])?)?;
        // shortcut: a login without a primary mail account cannot connect. Let the user choose
        // one if a server turns up that names none.
        let account = doc["primaryAccounts"][MAIL].as_str().ok_or(AccessLost)?;
        if !id(account) {
            return Err(Protocol);
        }
        let remote = &doc["accounts"][account];
        if !doc["capabilities"][MAIL].is_object()
            || !remote["accountCapabilities"][MAIL].is_object()
        {
            return Err(AccessLost);
        }
        let core = &doc["capabilities"][CORE];
        let positive = |key: &str| core[key].as_u64().filter(|n| *n > 0).ok_or(Protocol);
        positive("maxConcurrentRequests")?;
        positive("maxCallsInRequest")?;
        positive("maxObjectsInSet")?;
        let upload = if doc["capabilities"][SUBMISSION].is_object()
            && remote["accountCapabilities"][SUBMISSION].is_object()
            && positive("maxConcurrentUpload").is_ok()
        {
            doc["uploadUrl"]
                .as_str()
                .map(str::to_owned)
                .zip(positive("maxSizeUpload").ok())
        } else {
            None
        };
        Ok(Self {
            http,
            login: login.clone(),
            events: events::address(&home, &base, &doc["eventSourceUrl"]),
            open: None,
            home,
            base,
            api,
            account: account.to_owned(),
            state: string(&doc["state"])?.to_owned(),
            stale: false,
            idle: false,
            max_get: positive("maxObjectsInGet")? as usize,
            max_request: positive("maxSizeRequest")? as usize,
            writable: !remote["isReadOnly"].as_bool().ok_or(Protocol)?,
            upload,
            blobs: doc["capabilities"][BLOB].is_object()
                && remote["accountCapabilities"][BLOB].is_object(),
            download: doc["downloadUrl"].as_str().map(str::to_owned),
            running: None,
        })
    }

    fn request(&self, method: &str, mut args: Value) -> Result<RequestBuilder> {
        args["accountId"] = json!(self.account);
        let mut using = vec![CORE, MAIL];
        if method.starts_with("EmailSubmission/") || method == "Identity/get" {
            if self.upload.is_none() {
                return Err(AccessLost);
            }
            using.push(SUBMISSION);
        }
        if method.starts_with("Blob/") {
            using.push(BLOB);
        }
        let body = json!({"using":using, "methodCalls":[[method,args,"0"]]}).to_string();
        if body.len() > self.max_request.min(PAGE_BYTES) {
            return Err(Protocol);
        }
        let request = self.http.post(self.api.clone());
        let request = request.header(header::CONTENT_TYPE, "application/json");
        Ok(self.login.sign(request).body(body))
    }

    // A changed session invalidates a read. A valid write receipt still counts (D18, D19).
    fn unpack(&mut self, mut envelope: Value, method: &str) -> Result<(bool, Value)> {
        self.stale = string(&envelope["sessionState"])? != self.state;
        let responses = envelope["methodResponses"].as_array_mut().ok_or(Protocol)?;
        let response = match responses.as_mut_slice() {
            [only] => only,
            // RFC 8621 §7.5. The implicit filing result cannot undo acceptance.
            [send, filing]
                if method == "EmailSubmission/set"
                    && filing[2] == "0"
                    && (filing[0] == "error"
                        || (filing[0] == "Email/set"
                            && filing[1]["accountId"] == self.account)) =>
            {
                send
            }
            _ => return Err(Protocol),
        };
        let [name, args, tag] = response.as_array_mut().ok_or(Protocol)?.as_mut_slice() else {
            return Err(Protocol);
        };
        if tag != "0" || !args.is_object() {
            return Err(Protocol);
        }
        if name == "error" {
            return Ok((true, args.take()));
        }
        if name != method || args["accountId"] != self.account {
            return Err(Protocol);
        }
        Ok((false, args.take()))
    }

    async fn read(&mut self, method: &str, args: Value) -> Result<Value> {
        let mut request = self.request(method, args)?;
        if mem::take(&mut self.idle) {
            request = request.timeout(CONNECT_LIMIT);
        }
        let envelope = decode(ask(request).await?).await?;
        let (error, reply) = self.unpack(envelope, method)?;
        if self.stale {
            return Err(Interrupted);
        }
        if error {
            return Err(match string(&reply["type"])? {
                "cannotCalculateChanges" | "anchorNotFound" => Expired,
                "accountNotFound" | "accountNotSupportedByMethod" | "forbidden" => AccessLost,
                "serverUnavailable" | "serverFail" => Interrupted,
                "rateLimit" => Paused(Some(Duration::ZERO)),
                _ => Protocol,
            });
        }
        Ok(reply)
    }

    async fn blob(&mut self, blob: &str, from: u64) -> Result<Option<Piece>> {
        let args = json!({"ids":[blob],"properties":["data:asBase64","size"],
            "offset":from,"length":PIECE});
        let reply = self.read("Blob/get", args).await?;
        let Some([found]) = reply["list"].as_array().map(Vec::as_slice) else {
            let gone = reply["notFound"]
                .as_array()
                .is_some_and(|ids| !ids.is_empty());
            return if gone { Ok(None) } else { Err(Protocol) };
        };
        let size = found["size"].as_u64().ok_or(Protocol)?;
        let (bytes, damaged) = text::base64(string(&found["data:asBase64"])?);
        let next = from + bytes.len() as u64;
        // Anything else than what was asked for would put the file together wrongly.
        let expected = size.saturating_sub(from).min(PIECE as u64);
        if found["id"] != blob || damaged || bytes.len() as u64 != expected {
            return Err(Protocol);
        }
        Ok(Some(Piece {
            bytes,
            next: (next < size).then_some(next),
            damaged,
        }))
    }

    /// Reads on in a download, or starts it again if that broke or went elsewhere. Then the caller
    /// gets empty pieces until it is back at the same place.
    async fn stream(&mut self, blob: &str, from: u64) -> Result<Option<Piece>> {
        let fits = |old: &Download| old.blob == blob && old.at <= from;
        let mut running = match self.running.take().filter(fits) {
            Some(running) => running,
            None => {
                let address = self.download.as_ref().ok_or(AccessLost)?;
                let gaps = [
                    ("{accountId}", self.account.as_str()),
                    ("{blobId}", blob),
                    ("{type}", "application%2Foctet-stream"),
                    ("{name}", "attachment"),
                ];
                let fill = |address: String, (gap, value)| address.replace(gap, value);
                let address = gaps.into_iter().fold(address.clone(), fill);
                if address.contains(['{', '}']) {
                    return Err(Protocol);
                }
                let request = self.http.get(download(&self.home, &self.base, &address)?);
                let response = ask(self.login.sign(request).timeout(DOWNLOAD)).await?;
                if response.status().as_u16() == 404 {
                    return Ok(None);
                }
                check(&response)?;
                if response.headers().contains_key(header::CONTENT_ENCODING) {
                    return Err(Protocol);
                }
                Download {
                    blob: blob.to_owned(),
                    response,
                    held: Vec::new(),
                    at: 0,
                    used: Instant::now(),
                }
            }
        };
        let mut read = 0;
        let (bytes, more) = loop {
            let behind = (from - running.at).min(running.held.len() as u64);
            running.held.drain(..behind as usize);
            running.at += behind;
            if running.held.len() >= PIECE {
                let rest = running.held.split_off(PIECE);
                break (mem::replace(&mut running.held, rest), true);
            }
            // One call must not take as long as all that was there before.
            if read >= PIECE && running.at < from {
                break (Vec::new(), true);
            }
            match more(&mut running.response).await? {
                Some(chunk) => {
                    read += chunk.len();
                    running.held.extend_from_slice(&chunk);
                }
                None if running.at < from => return Err(Protocol),
                None => break (mem::take(&mut running.held), false),
            }
        };
        let next = from + bytes.len() as u64;
        if more {
            running.at += bytes.len() as u64;
            running.used = Instant::now();
            self.running = Some(running);
        }
        Ok(Some(Piece {
            bytes,
            next: more.then_some(next),
            damaged: false,
        }))
    }

    // Require exactly one answer per requested id, including notFound (ADR-0009).
    async fn get(&mut self, wanted: &[&str], text: bool) -> Result<Vec<(String, Item)>> {
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let mut properties = vec!["id", "keywords", "mailboxIds"];
        if text {
            properties.extend(["subject", "preview", "from", "receivedAt"]);
        }
        let reply = self
            .read("Email/get", json!({"ids":wanted,"properties":properties}))
            .await?;
        string(&reply["state"])?;
        let mut missing: BTreeSet<_> = wanted.iter().copied().collect();
        let mut changes = Vec::with_capacity(wanted.len());
        for email in reply["list"].as_array().ok_or(Protocol)? {
            let key = string(&email["id"])?;
            if !missing.remove(key) {
                return Err(Protocol);
            }
            let marks = marks(email)?;
            let item = if text {
                // Only for showing. A message without a text has no preview on some servers, and
                // must not keep the others from arriving.
                let field = |name: &str| email[name].as_str().unwrap_or("");
                let subject = field("subject");
                let envelope = Envelope {
                    sender: text::line(&from(&email["from"])),
                    subject: text::line(&label(subject)),
                    received: email["receivedAt"].as_str().and_then(unix).unwrap_or(0),
                };
                let text = format!("{subject}\n{}", field("preview"));
                Item::Put(text, envelope, marks)
            } else {
                Item::Mark(marks)
            };
            changes.push((key.to_owned(), item));
        }
        for key in ids(&reply["notFound"], wanted.len())? {
            if !missing.remove(key) {
                return Err(Protocol);
            }
            changes.push((key.to_owned(), Item::Gone));
        }
        if !missing.is_empty() {
            return Err(Protocol);
        }
        Ok(changes)
    }

    async fn scan(&mut self, token: Option<&str>, limit: usize) -> Result<Batch> {
        let mut query =
            json!({"limit":limit, "sort":[{"property":"receivedAt","isAscending":false}]});
        let (anchor, state) = if let Some(token) = token {
            let (anchor, state) = token
                .split_once(':')
                .filter(|(a, _)| id(a))
                .ok_or(Expired)?;
            query["anchor"] = json!(anchor);
            query["anchorOffset"] = json!(1);
            (Some(anchor), state.to_owned())
        } else {
            // queryState tracks order, not Email changes. Capture the Email state before
            // the first query so the first delta covers edits made during the scan.
            let get = self
                .read("Email/get", json!({"ids":[],"properties":["id"]}))
                .await?;
            if get["list"] != json!([]) || get["notFound"] != json!([]) {
                return Err(Protocol);
            }
            (None, string(&get["state"])?.to_owned())
        };
        let reply = self.read("Email/query", query).await?;
        let effective = match reply.get("limit") {
            None => limit,
            Some(n) => n
                .as_u64()
                .filter(|n| *n > 0 && *n <= limit as u64)
                .ok_or(Protocol)? as usize,
        };
        let keys = ids(&reply["ids"], effective)?;
        let position = reply["position"].as_u64().ok_or(Protocol)?;
        if anchor.is_some_and(|a| keys.contains(&a)) || (anchor.is_none() && position != 0) {
            return Err(Protocol);
        }
        let coverage = if keys.len() == effective {
            Coverage::Part(format!("{}:{state}", keys.last().ok_or(Protocol)?))
        } else {
            Coverage::Full(state)
        };
        Ok(Batch {
            coverage,
            changes: self.get(&keys, true).await?,
        })
    }

    async fn delta(&mut self, since: &str, limit: usize) -> Result<Batch> {
        let reply = self
            .read(
                "Email/changes",
                json!({"sinceState":since,"maxChanges":limit}),
            )
            .await?;
        let cursor = string(&reply["newState"])?;
        let more = reply["hasMoreChanges"].as_bool().ok_or(Protocol)?;
        let mut created = ids(&reply["created"], limit)?;
        let mut updated = ids(&reply["updated"], limit - created.len())?;
        let destroyed = ids(&reply["destroyed"], limit - created.len() - updated.len())?;
        if reply["oldState"] != since
            || (since == cursor
                && (more || !created.is_empty() || !updated.is_empty() || !destroyed.is_empty()))
        {
            return Err(Protocol);
        }
        // RFC 8620 §5.2 permits overlap. Delete wins over create, create over update.
        created.retain(|key| !destroyed.contains(key));
        updated.retain(|key| !destroyed.contains(key) && !created.contains(key));
        let mut changes = self.get(&created, true).await?;
        changes.extend(self.get(&updated, false).await?);
        changes.extend(
            destroyed
                .into_iter()
                .map(|key| (key.to_owned(), Item::Gone)),
        );
        Ok(Batch {
            coverage: Coverage::Delta {
                cursor: cursor.to_owned(),
                more,
            },
            changes,
        })
    }

    async fn set(&mut self, key: &str, patch: Value) -> Written {
        self.send_set(key, json!({"update":{(key):patch}})).await
    }

    async fn send_set(&mut self, key: &str, args: Value) -> Written {
        if !self.writable {
            return Written::Refused(Refusal::Forbidden);
        }
        let Ok(request) = self.request("Email/set", args) else {
            return Written::Refused(Refusal::Invalid);
        };
        let answer = async { decode(ask(request).await?).await };
        let envelope = match answer.await {
            Ok(reply) => reply,
            Err(failure @ (Paused(_) | LoginRefused | AccessLost | Untrusted)) => {
                return Written::NotSent(failure);
            }
            Err(_) => return Written::Unknown,
        };
        let Ok((error, reply)) = self.unpack(envelope, "Email/set") else {
            return Written::Unknown;
        };
        if error {
            return match reply["type"].as_str() {
                Some("stateMismatch") => Written::Refused(Refusal::Conflict),
                Some("accountReadOnly" | "forbidden") => Written::Refused(Refusal::Forbidden),
                Some("accountNotFound" | "accountNotSupportedByMethod") => {
                    Written::NotSent(AccessLost)
                }
                Some("invalidArguments") => Written::Refused(Refusal::Invalid),
                Some("unknownMethod") => Written::Refused(Refusal::Unsupported),
                _ => Written::Unknown,
            };
        }
        receipt(&reply, key)
    }

    /// Removes a message for good, if it is in the trash and nowhere else. It keeps its ID wherever
    /// it goes, so somebody may have taken it out again. The server only does it if nothing
    /// changed since that was looked up.
    async fn destroy(&mut self, key: &str, trash: &str) -> Written {
        if !self.writable {
            return Written::Refused(Refusal::Forbidden);
        }
        for _ in 0..TRIES {
            let args = json!({"ids":[key],"properties":["id","mailboxIds"]});
            let reply = match self.read("Email/get", args).await {
                Ok(reply) => reply,
                Err(failure) => return Written::NotSent(failure),
            };
            if reply["notFound"] == json!([key]) {
                return Written::Done;
            }
            let Some(state) = reply["state"].as_str() else {
                return Written::NotSent(Protocol);
            };
            let found = &reply["list"][0];
            if found["id"] != key || found["mailboxIds"] != json!({(trash):true}) {
                return Written::Refused(Refusal::Conflict);
            }
            let args = json!({"ifInState":state,"destroy":[key]});
            match self.send_set(key, args).await {
                // Any change in the account does that. Nothing was removed.
                Written::Refused(Refusal::Conflict) => {}
                written => return written,
            }
        }
        Written::NotSent(Interrupted)
    }

    /// Makes the archive and returns its ID. The move itself was not sent yet, so any error
    /// leaves it as it was.
    async fn create(&mut self) -> std::result::Result<String, Written> {
        if !self.writable {
            return Err(Written::Refused(Refusal::Forbidden));
        }
        let args = json!({"create":{"new":{"name":ARCHIVE,"role":Goal::Archive.role()}}});
        match self.read("Mailbox/set", args).await {
            Ok(reply) => {
                let made = reply["created"]["new"]["id"].as_str().filter(|key| id(key));
                let made = made.map(str::to_owned);
                made.ok_or(Written::Refused(Refusal::Unsupported))
            }
            // Trying again would not help.
            Err(Protocol) => Err(Written::Refused(Refusal::Unsupported)),
            Err(failure) => Err(Written::NotSent(failure)),
        }
    }
}

fn receipt(reply: &Value, key: &str) -> Written {
    let only = |name: &str| {
        reply[name]
            .as_object()
            .filter(|map| map.len() == 1)
            .and_then(|map| map.get(key))
    };
    let empty = |name: &str| reply[name].is_null() || reply[name] == json!({});
    if !reply["newState"].is_string() {
        return Written::Unknown;
    }
    if reply["destroyed"] == json!([key]) && empty("notDestroyed") {
        return Written::Done;
    }
    if empty("notUpdated") && only("updated").is_some_and(|v| v.is_null() || v.is_object()) {
        return Written::Done;
    }
    let refused = only("notUpdated").or(only("notDestroyed"));
    if let Some(error) = refused.filter(|_| empty("updated")) {
        return match error["type"].as_str() {
            Some("notFound") => Written::Refused(Refusal::Gone),
            Some("forbidden") => Written::Refused(Refusal::Forbidden),
            Some("invalidPatch" | "invalidProperties") => Written::Refused(Refusal::Invalid),
            _ => Written::Unknown,
        };
    }
    Written::Unknown
}

fn kind(part: &Value) -> String {
    part["type"].as_str().unwrap_or("").to_ascii_lowercase()
}

fn attachment(part: &Value) -> Attachment {
    Attachment {
        name: part["name"].as_str().unwrap_or("").to_owned(),
        kind: kind(part),
        size: Some(part["size"].as_u64().unwrap_or(0)),
    }
}

/// All that is not shown as text. Pictures between the texts are not in the server's list of the
/// attachments (RFC 8621 §4.1.4), but Aether does not show those.
fn enclosed(email: &Value) -> Vec<&Value> {
    let list = |name: &str| email[name].as_array().into_iter().flatten();
    let mut all: Vec<_> = list("attachments").collect();
    for part in list("textBody").chain(list("htmlBody")) {
        let known = |other: &&Value| other["partId"] == part["partId"];
        if !kind(part).starts_with("text/") && !all.iter().any(known) {
            all.push(part);
        }
    }
    all
}

/// What a message says about its parts. What the server left out or got wrong is not shown.
fn parts(email: &Value) -> Parts {
    let list = |name: &str| email[name].as_array().into_iter().flatten();
    let mut cut = false;
    let mut values = |name: &str| -> Vec<(String, bool)> {
        let texts = list(name).filter(|part| kind(part).starts_with("text/"));
        let texts = texts.filter_map(|part| {
            let value = &email["bodyValues"][part["partId"].as_str()?];
            cut |= value["isTruncated"] == true;
            Some((
                value["value"].as_str()?.to_owned(),
                kind(part) == "text/html",
            ))
        });
        texts.collect()
    };
    let text = values("textBody");
    let html = values("htmlBody").into_iter().filter(|(_, html)| *html);
    let html = html.map(|(text, _)| text).collect();
    let attachments = enclosed(email).into_iter().map(attachment);
    let ids = |name: &str| -> Vec<String> {
        let ids = list(name).filter_map(Value::as_str);
        ids.map(str::to_owned).collect()
    };
    let people = |name: &str| -> Vec<Person> {
        let people = list(name).filter_map(|one| {
            let name = one["name"].as_str().unwrap_or("");
            Some((name.to_owned(), one["email"].as_str()?.to_owned()))
        });
        people.collect()
    };
    let head = Letterhead {
        id: ids("messageId").pop(),
        references: ids("references"),
        in_reply_to: ids("inReplyTo"),
        reply_to: people("replyTo"),
        from: people("from"),
        to: people("to"),
        cc: people("cc"),
    };
    Parts {
        text,
        html,
        attachments: attachments.collect(),
        cut,
        head: head.into(),
    }
}

fn email_id<'a>(folder: &str, remote: &'a str) -> Option<&'a str> {
    let (account, key) = remote.split_once('/')?;
    (account == folder && id(key)).then_some(key)
}

impl Mailbox for Jmap {
    async fn folders(&mut self) -> Result<Vec<String>> {
        self.pages_left = PAGES_PER_ROUND;
        // Every round starts here.
        let kept = self.session.as_ref().is_some_and(|s| !s.stale);
        let session = self.connect().await?;
        // Nobody reads it any more.
        session
            .running
            .take_if(|running| running.used.elapsed() > CALL_LIMIT);
        session.idle = kept;
        Ok(vec![session.account.clone()])
    }

    async fn mailboxes(&mut self, folder: &str) -> Result<Vec<Place>> {
        if self.asked.is_some_and(|asked| asked.elapsed() < NAMES) {
            return Ok(Vec::new());
        }
        let session = self.enter(folder).await?;
        let args = json!({"ids":null,"properties":["id","name","role","parentId"]});
        let places = match session.read("Mailbox/get", args).await {
            Ok(reply) => places(&reply),
            // Mail is worth more than names. A server may refuse to list very many mailboxes.
            Err(Protocol) => Vec::new(),
            Err(failure) => return Err(failure),
        };
        self.asked = Some(Instant::now());
        self.places.clone_from(&places);
        Ok(places)
    }

    async fn page(&mut self, folder: &str, from: Position<'_>, limit: usize) -> Result<Batch> {
        if limit == 0 {
            return Err(Protocol);
        }
        self.pages_left = self.pages_left.checked_sub(1).ok_or(Interrupted)?;
        for attempt in 0..2 {
            let session = self.enter(folder).await?;
            let size = limit.min(session.max_get);
            let page = match from {
                Position::Start => session.scan(None, size).await,
                Position::Resume(token) => session.scan(Some(token), size).await,
                Position::Since(state) => session.delta(state, size).await,
                // This adapter never asks for one.
                Position::Compare { .. } => return Err(Protocol),
            };
            if attempt == 0 && session.stale && matches!(page, Err(Interrupted)) {
                continue;
            }
            let mut batch = page?;
            let named = |key: &str| self.places.iter().any(|place| place.remote == key);
            for (key, item) in &mut batch.changes {
                *key = format!("{folder}/{key}");
                if let Item::Put(_, _, marks) | Item::Mark(marks) = item
                    && !marks.mailboxes.iter().all(|key| named(key))
                {
                    self.asked = None;
                }
            }
            if let Coverage::Full(state) | Coverage::Delta { cursor: state, .. } = &batch.coverage {
                self.state = Some(state.clone());
            }
            return Ok(batch);
        }
        Err(Interrupted)
    }

    async fn write(&mut self, folder: &str, change: &Mutation) -> Written {
        let Some(key) = email_id(folder, &change.id).filter(|_| keyword(&change.flag)) else {
            return Written::Refused(Refusal::Invalid);
        };
        let escaped = change.flag.replace('~', "~0").replace('/', "~1");
        let path = format!("keywords/{escaped}");
        match self.enter_to_write(folder).await {
            // PatchObject removes a keyword with null. False is not a valid keyword value.
            Ok(session) => {
                let patch = json!({(path):change.on.then_some(true)});
                session.set(key, patch).await
            }
            Err(error) => Written::NotSent(error),
        }
    }

    async fn relocate(&mut self, folder: &str, wish: &Move) -> Written {
        let Some(key) = email_id(folder, &wish.id) else {
            return Written::Refused(Refusal::Invalid);
        };
        if wish.to == Goal::Nowhere {
            let trash = match target(&self.places, Goal::Trash) {
                Ok(Some(trash)) => trash.remote.clone(),
                _ => return Written::Refused(Refusal::Unsupported),
            };
            return match self.enter_to_write(folder).await {
                Ok(session) => session.destroy(key, &trash).await,
                Err(error) => Written::NotSent(error),
            };
        }
        let mut to = target(&self.places, wish.to).map(|place| place.cloned());
        if let Ok(None) = to {
            // Somebody may have made one since the names were read. The next round stores them.
            self.asked = None;
            if let Err(error) = self.mailboxes(folder).await {
                return Written::NotSent(error);
            }
            self.asked = None;
            to = target(&self.places, wish.to).map(|place| place.cloned());
        }
        let to = match to {
            Ok(place) => place.map(|place| place.remote),
            Err(unclear) => return unclear,
        };
        let leaving = self.leaving(wish.to);
        if leaving.is_empty() {
            return Written::Refused(Refusal::Unsupported);
        }
        let session = match self.enter_to_write(folder).await {
            Ok(session) => session,
            Err(error) => return Written::NotSent(error),
        };
        let to = match to {
            Some(to) => to,
            None => match session.create().await {
                Ok(made) => {
                    self.places.push(Place {
                        remote: made.clone(),
                        name: ARCHIVE.into(),
                        role: Some(wish.to.role().into()),
                    });
                    made
                }
                Err(written) => return written,
            },
        };
        let patch = match wish.to {
            // Out of every other one (RFC 8621 §4.6).
            Goal::Trash => json!({"mailboxIds":{(to):true}}),
            // Removing it from one where it is not changes nothing (RFC 8620 §5.3).
            _ => {
                let path = |key: &str| format!("mailboxIds/{key}");
                let left = leaving.iter().map(|key| (path(key), Value::Null));
                left.chain([(path(&to), Value::Bool(true))]).collect()
            }
        };
        match self.enter(folder).await {
            Ok(session) => session.set(key, patch).await,
            Err(error) => Written::NotSent(error),
        }
    }

    async fn relocated(&mut self, folder: &str, wish: &Move) -> Result<bool> {
        let Some(marks) = self.observe(folder, &wish.id).await? else {
            return Ok(true);
        };
        Ok(match (wish.to, target(&self.places, wish.to)) {
            (Goal::Trash, Ok(Some(trash))) => marks.mailboxes.iter().eq([&trash.remote]),
            (Goal::Trash, _) => return Err(Protocol),
            (Goal::Nowhere, _) => false,
            (to, _) => match &*self.leaving(to) {
                [] => return Err(Protocol),
                left => !left.iter().any(|key| marks.mailboxes.contains(key)),
            },
        })
    }

    async fn observe(&mut self, folder: &str, remote: &str) -> Result<Option<Marks>> {
        let key = email_id(folder, remote).ok_or(Protocol)?;
        let session = self.enter(folder).await?;
        match session.get(&[key], false).await?.pop() {
            Some((_, Item::Mark(marks))) => Ok(Some(marks)),
            Some((_, Item::Gone)) => Ok(None),
            _ => Err(Protocol),
        }
    }

    async fn bodies(
        &mut self,
        folder: &str,
        ids: &[String],
        limit: u32,
    ) -> Result<Vec<(String, Body)>> {
        let keys: Vec<_> = ids
            .iter()
            .map(|id| email_id(folder, id).ok_or(Protocol))
            .collect::<Result<_>>()?;
        let session = self.enter(folder).await?;
        let mut found = Vec::new();
        for keys in keys.chunks(session.max_get) {
            let args = json!({
                "ids": keys,
                "properties": ["id", "bodyValues", "textBody", "htmlBody", "attachments",
                    "messageId", "references", "inReplyTo", "replyTo", "from", "to", "cc"],
                "bodyProperties": ["partId", "type", "name", "size"],
                "fetchTextBodyValues": true,
                "fetchHTMLBodyValues": true,
                "maxBodyValueBytes": limit,
            });
            let reply = session.read("Email/get", args).await?;
            for email in reply["list"].as_array().ok_or(Protocol)? {
                let key = string(&email["id"])?;
                if !keys.contains(&key) {
                    return Err(Protocol);
                }
                found.push((format!("{folder}/{key}"), Body::Parts(parts(email))));
            }
        }
        Ok(found)
    }

    async fn files(&mut self, folder: &str, id: &str) -> Result<Option<Vec<File>>> {
        let key = email_id(folder, id).ok_or(Protocol)?;
        let session = self.enter(folder).await?;
        let args = json!({
            "ids": [key],
            "properties": ["id", "textBody", "htmlBody", "attachments"],
            "bodyProperties": ["partId", "blobId", "type", "name", "size", "cid"],
        });
        let reply = session.read("Email/get", args).await?;
        let Some(email) = reply["list"].as_array().ok_or(Protocol)?.first() else {
            return Ok(None);
        };
        if email["id"] != key {
            return Err(Protocol);
        }
        let file = |part: &Value| {
            let blob = part["blobId"].as_str().filter(|blob| self::id(blob))?;
            let attachment = text::tidy(attachment(part));
            let most = attachment.size?;
            Some(File {
                attachment,
                cid: part["cid"].as_str().and_then(text::content_id),
                part: blob.to_owned(),
                most,
            })
        };
        let all = enclosed(email).into_iter().take(ATTACHMENTS);
        Ok(Some(all.filter_map(file).collect()))
    }

    async fn piece(
        &mut self,
        folder: &str,
        _: &str,
        part: &str,
        from: u64,
    ) -> Result<Option<Piece>> {
        if !id(part) {
            return Err(Protocol);
        }
        let session = self.enter(folder).await?;
        match session.blobs {
            true => session.blob(part, from).await,
            false => session.stream(part, from).await,
        }
    }

    async fn listen(
        &mut self,
        mut stop: Pin<&mut (impl Future<Output = ()> + Send)>,
    ) -> Result<Option<String>> {
        let Some(session) = self.session.as_mut().filter(|session| !session.stale) else {
            stop.await;
            return Ok(None);
        };
        let news = session.listen(self.state.as_deref(), stop.as_mut()).await?;
        Ok(news.then(|| session.account.clone()))
    }

    fn disconnect(&mut self) {
        self.session = None;
    }
}
