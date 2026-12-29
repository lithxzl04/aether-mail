//! IMAP over TLS with a password (ADR-0011). One scope per folder, with message IDs
//! `UIDVALIDITY/UID`. See ADR-0009 and trials D7–12.
use super::{
    ANSWER_LIMIT, ARCHIVE, Batch, Body, CALL_LIMIT, Coverage, Envelope, Failure, File, Goal, Item,
    Mailbox, Marks, Move, Mutation, PIECE, Piece, Place, Position, Refusal, SENT, TEXT_BYTES,
    Written,
    jmap::submission::message_id,
    label, recognize, target,
    text::{self, ATTACHMENTS, Address, Behind, Found, Header, Part, time},
    unless,
};
use crate::{
    outbox::since_1970,
    tls::{self, CONNECT_LIMIT},
};
use Failure::{AccessLost, Expired, Interrupted, LoginRefused, Protocol};
use aether_storage::Server;
use imap_next::{
    Interrupt, Io, State,
    client::{Client, Error, Event, Options},
    imap_types::{
        auth::{AuthMechanism, AuthenticateData},
        command::{Command, CommandBody, FetchModifier, SelectParameter},
        core::{AString, Atom, Vec1},
        extensions::{
            binary::LiteralOrLiteral8,
            enable::CapabilityEnable,
            uidplus::{UidElement, UidSet},
        },
        fetch::{self, MacroOrMessageDataItemNames, MessageDataItem, MessageDataItemName, Section},
        flag::{Flag, FlagFetch, FlagNameAttribute, FlagPerm, StoreResponse, StoreType},
        mailbox::Mailbox as Name,
        response::{Capability, Code, Data, GreetingKind, Status, StatusBody, StatusKind},
        search::SearchKey,
        secret::Secret,
        sequence::{SeqOrUid, Sequence, SequenceSet},
    },
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    future::pending,
    num::NonZeroU32,
    pin::{Pin, pin},
    sync::Arc,
    time::Duration,
    vec::IntoIter,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};
use tokio_rustls::{client::TlsStream, rustls::ClientConfig};
use tracing::level_filters::STATIC_MAX_LEVEL;
use zeroize::Zeroizing;

// imap-next traces every line it sends, passwords included.
const _: () = assert!(STATIC_MAX_LEVEL.into_level().is_none());

/// Bound on one response. The library holds it in memory until it is complete.
const RESPONSE: u32 = 1 << 20;
/// Bound on what is held in memory at once: folders, or changes in one flag report or
/// comparison.
const HELD: usize = if cfg!(test) { 100 } else { 10_000 };
/// How many messages of a scan are asked for at once. Something else that has to go first waits
/// until the server has sent them.
const PART: u32 = if cfg!(test) { 6 } else { 1000 };
/// How long flags may be out of date where only a comparison shows that they changed.
const COMPARE_EVERY: Duration = Duration::from_secs(600);
/// The same where the server says so itself, in case it leaves something out.
const COMPARE_ANYWAY: Duration = Duration::from_secs(24 * 60 * 60);
const INBOX: &str = "INBOX";
/// How long a server may take to end IDLE. A user can be waiting for it.
const LEAVE_LIMIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
/// Longer senders and subjects together are cut, so that a full page stays under the page cap.
const HEADER: u32 = 8192;
/// The subject of a message whose own one cannot be read, so that it does not go missing.
// shortcut: it stays until the folder is scanned again. Replace it when whole messages are read.
const UNREADABLE: &str = "(Aether could not read this message)";
/// IMAP system flags and the names JMAP gives them.
const SYSTEM: [(&str, Flag<'static>); 4] = [
    ("$answered", Flag::Answered),
    ("$draft", Flag::Draft),
    ("$flagged", Flag::Flagged),
    ("$seen", Flag::Seen),
];

type Result<T> = std::result::Result<T, Failure>;

pub struct Imap {
    tls: Arc<ClientConfig>,
    server: Server,
    /// Every new connection needs it.
    password: Zeroizing<String>,
    connection: Option<Connection>,
    /// The folders as they were last listed, and what the names of new ones start with.
    places: Vec<Place>,
    root: String,
    pub(super) compare_every: Duration,
}

/// How far a folder has been read. This is both the scan token and the cursor: every UID below
/// `next` was returned, and changes to those after `modseq` were not.
#[derive(Clone, Copy, PartialEq)]
struct Spot {
    epoch: u32,
    /// Zero without QRESYNC and CONDSTORE.
    modseq: u64,
    next: u32,
    /// Without QRESYNC, how many messages are below `next`. A server with another number has
    /// deleted some.
    count: u32,
    /// Without QRESYNC, when the last comparison began, in seconds since 1970.
    compared: u64,
}

struct Selected {
    folder: String,
    epoch: u32,
    modseq: u64,
    next: u32,
    /// Messages when the folder was opened, less those removed since. Newer ones do not count.
    exists: u32,
    writable: bool,
    /// The flags that can be stored, and whether new keywords can be made.
    permanent: Option<(BTreeSet<String>, bool)>,
}

impl Selected {
    /// Differs if anything changed that the server would report.
    fn look(&self) -> [u64; 4] {
        let [epoch, next, exists] = [self.epoch, self.next, self.exists].map(u64::from);
        [epoch, next, exists, self.modseq]
    }
}

/// What is left of an answer that did not fit in one page. It is only good for a request that
/// continues at `at`.
struct Ahead {
    at: Spot,
    /// The rest of a server report, or the deletions that a comparison found. It has no
    /// checkpoint inside, so `at` stays until it ends.
    report: IntoIter<(u32, Item)>,
    /// Messages that a comparison found and that are not stored, with their flags.
    missing: BTreeMap<u32, BTreeSet<String>>,
    /// Where `at` moves once both are returned.
    settled: Option<Spot>,
    /// UIDs from here on arrived after the folder was selected.
    end: u32,
    /// The tag of a running FETCH whose responses are still being read, and where it ends.
    fetch: Option<String>,
    until: u32,
    /// Where the parts of a scan end, by the last UID of each.
    parts: BTreeSet<u32>,
    /// Without QRESYNC, new messages are counted.
    count_new: bool,
    /// Whether another number of messages calls for a comparison. Not after there was one.
    check_count: bool,
    comparison: Comparison,
}

/// What a page is for.
enum Way<'a> {
    Scan,
    /// Without CONDSTORE it compares if the last comparison is this old.
    Delta {
        every: Duration,
    },
    Compare(&'a [(String, Marks)]),
}

enum Comparison {
    /// Not needed, or done.
    None,
    /// Needed whatever the server says about the number of messages.
    Due,
    Running(Listing),
}

/// The server's list of UIDs and flags, read side by side with the stored messages.
struct Listing {
    /// The tag of the running FETCH, until it has ended.
    tag: Option<String>,
    began: u64,
    /// The first message that was not compared yet, and the last UID that came in order. Flags
    /// that cannot be read are left out.
    held: Option<(u32, Option<BTreeSet<String>>)>,
    last: u32,
    /// How many messages the server named, and how many are stored.
    named: u32,
    stored: u32,
    /// Stored but not named, so far.
    gone: BTreeSet<u32>,
    /// Named but not stored.
    missing: BTreeMap<u32, BTreeSet<String>>,
    /// A flag changed while the list was read, so the next poll has to compare again.
    stale: bool,
}

struct Connection {
    socket: TlsStream<TcpStream>,
    client: Client,
    tags: u32,
    /// A command has not completed. After a dropped call the next one must not start.
    busy: bool,
    /// How long the server may send nothing while it owes an answer.
    patience: Duration,
    /// The server confirmed QRESYNC, so it reports changed flags and deletions.
    qresync: bool,
    /// It has CONDSTORE, so it reports changed flags, but no deletions.
    condstore: bool,
    /// The server has MOVE (RFC 6851).
    moves: bool,
    /// It can remove single messages (RFC 4315).
    removes: bool,
    /// It says when something changes in the open folder (RFC 2177). False again once it refused.
    idles: bool,
    selected: Option<Selected>,
    ahead: Option<Ahead>,
    /// What the inbox looked like when it was last read.
    seen: Option<[u64; 4]>,
}

/// What matters during IDLE.
enum Heard {
    Accepted,
    /// Something changed in the folder.
    News,
    /// IDLE is over, or never began.
    Ended,
}

enum Reply {
    /// A FETCH answer.
    Message(Message),
    Data(Data<'static>),
    Code(Code<'static>),
    End(StatusBody<'static>),
}

/// Why there is no event.
enum Broken {
    Failed(Failure),
    /// The library could not read this answer. It goes on with the next one.
    Rejected(Secret<Box<[u8]>>),
}

impl From<Failure> for Broken {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure)
    }
}

impl From<Broken> for Failure {
    fn from(broken: Broken) -> Self {
        match broken {
            Broken::Failed(failure) => failure,
            Broken::Rejected(_) => Protocol,
        }
    }
}

impl Spot {
    fn parse(token: &str) -> Option<Self> {
        let mut parts = token.split(' ');
        let spot = Self {
            epoch: parts.next()?.parse().ok()?,
            modseq: parts.next()?.parse().ok()?,
            next: parts.next()?.parse().ok()?,
            count: parts.next()?.parse().ok()?,
            compared: parts.next()?.parse().ok()?,
        };
        (parts.next().is_none() && spot.epoch > 0 && spot.next > 0).then_some(spot)
    }

    fn token(&self) -> String {
        let Self {
            epoch,
            modseq,
            next,
            count,
            compared,
        } = self;
        format!("{epoch} {modseq} {next} {count} {compared}")
    }
}

/// Padded, so that IDs sort like UIDs.
fn id(epoch: u32, uid: u32) -> String {
    format!("{epoch}/{uid:010}")
}

/// Flags as Aether stores them.
fn names(flags: impl IntoIterator<Item = String>) -> BTreeSet<String> {
    let system = |name: &str| SYSTEM.iter().any(|(system, _)| *system == name);
    let name = |flag: String| {
        let name = flag.to_ascii_lowercase();
        match name.strip_prefix('\\').map(|name| format!("${name}")) {
            Some(name) if name == "$recent" => None,
            Some(name) if system(&name) => Some(name),
            // A keyword must not pass for a system flag.
            _ => (!system(&name)).then_some(name),
        }
    };
    flags.into_iter().filter_map(name).collect()
}

fn flag(name: &str) -> Option<Flag<'static>> {
    if let Some((_, flag)) = SYSTEM.iter().find(|(system, _)| *system == name) {
        return Some(flag.clone());
    }
    let plain = !name.contains(|c: char| c == '\\' || c.is_ascii_uppercase());
    let atom = Atom::try_from(name.to_owned()).ok().filter(|_| plain);
    atom.map(Flag::keyword)
}

struct Message {
    uid: Option<u32>,
    flags: Option<BTreeSet<String>>,
    header: Option<Header>,
    /// The message itself, or its beginning.
    body: Option<Vec<u8>>,
    /// A piece of one part or of its header, and where the piece starts.
    part: Option<(u32, Vec<u8>)>,
    /// How long the whole message is.
    size: Option<u32>,
    /// When the server received it, in seconds since 1970.
    received: Option<i64>,
    /// The answer could only be read in part.
    cut: bool,
}

/// What a list shows of a message, apart from its marks.
struct Head {
    header: Header,
    received: i64,
}

impl Head {
    fn unreadable() -> Self {
        let subject = UNREADABLE.to_owned();
        let sender = String::new();
        Self {
            header: Header { sender, subject },
            received: 0,
        }
    }
}

impl Message {
    /// `None` if the answer has no header. One that cannot be read counts as unreadable.
    fn head(&mut self) -> Option<Head> {
        let received = self.received.unwrap_or(0);
        self.header.take().map(|header| Head { header, received })
    }

    fn new(items: Vec1<MessageDataItem<'static>>) -> Self {
        let (mut uid, mut flags, mut header, mut received) = (None, None, None, None);
        let (mut body, mut part, mut size) = (None, None, None);
        for item in items {
            match item {
                MessageDataItem::Uid(n) => uid = Some(n.get()),
                MessageDataItem::Flags(list) => {
                    flags = Some(names(list.iter().filter_map(|flag| match flag {
                        FlagFetch::Flag(flag) => Some(flag.to_string()),
                        // Only says which session saw the message first.
                        FlagFetch::Recent => None,
                    })));
                }
                MessageDataItem::InternalDate(time) => received = Some(time.as_ref().timestamp()),
                MessageDataItem::BodyExt {
                    section: None,
                    data,
                    ..
                } => body = data.into_option().map(Cow::into_owned),
                MessageDataItem::BodyExt {
                    section: Some(Section::Part(_) | Section::Mime(_)),
                    origin,
                    data,
                } => {
                    let data = data.into_option().unwrap_or_default().into_owned();
                    part = Some((origin.unwrap_or(0), data));
                }
                MessageDataItem::Rfc822Size(n) => size = Some(n),
                // No other section is ever asked for.
                MessageDataItem::BodyExt { data, .. } => {
                    header = Some(read(&data.into_option().unwrap_or_default()));
                }
                _ => {}
            }
        }
        Self {
            uid,
            flags,
            header,
            body,
            part,
            size,
            received,
            cut: false,
        }
    }

    /// Reads what it can of a FETCH answer that the library rejected: its items up to the first
    /// one that is unknown or broken. With a wrong UID another message would count as deleted,
    /// so it has to stand before the flags, where no stray bracket can mislead, or the answer
    /// has to be understood to its end.
    fn salvage(answer: &[u8]) -> Option<Self> {
        let (_, rest) = number(after(answer, "* ")?)?;
        let mut rest = after(rest, " FETCH (")?;
        let mut this = Self {
            uid: None,
            flags: None,
            header: None,
            body: None,
            part: None,
            size: None,
            received: None,
            cut: true,
        };
        let mut sure = false;
        while this.cut {
            // Nothing comes twice, unless a list ended in the wrong place.
            let read = if this.uid.is_none()
                && let Some(text) = after(rest, "UID ")
            {
                number(text).filter(|(uid, _)| *uid > 0).map(|(uid, text)| {
                    this.uid = Some(uid);
                    sure = this.flags.is_none();
                    text
                })
            } else if this.flags.is_none()
                && let Some(text) = after(rest, "FLAGS (")
            {
                // A stray bracket can end the list too early. A write that removes a flag would
                // then look confirmed, so only a known item may follow.
                let ends = |rest: &[u8]| {
                    let next = [" UID ", " MODSEQ (", " BODY[", " INTERNALDATE \""];
                    let uid = usize::from(this.uid.is_some());
                    rest == b")\r\n" || next[uid..].iter().any(|item| after(rest, item).is_some())
                };
                list(text)
                    .filter(|(_, rest)| ends(rest))
                    .map(|(flags, text)| {
                        let flags =
                            String::from_utf8_lossy(flags).replace(char::is_control, "\u{fffd}");
                        this.flags = Some(names(flags.split_whitespace().map(str::to_owned)));
                        text
                    })
            } else if let Some(text) = after(rest, "MODSEQ (") {
                list(text).map(|(_, text)| text)
            } else if let Some(text) = after(rest, "INTERNALDATE \"") {
                let end = text.iter().position(|c| *c == b'"')?;
                this.received = str::from_utf8(&text[..end]).ok().and_then(time);
                Some(&text[end + 1..])
            } else if let Some(text) = after(rest, "RFC822.SIZE ") {
                number(text).map(|(size, text)| {
                    this.size = Some(size);
                    text
                })
            } else if let Some(text) = after(rest, "BODY[") {
                let first = *text.first()?;
                let (origin, length, text) = length(text)?;
                text.split_at_checked(length).map(|(data, text)| {
                    match first {
                        b']' => this.body = Some(data.to_vec()),
                        b'1'..=b'9' => this.part = Some((origin, data.to_vec())),
                        _ => this.header = Some(read(data)),
                    }
                    text
                })
            } else {
                None
            };
            match read {
                Some(b")\r\n") => this.cut = false,
                Some(text) => match after(text, " ") {
                    Some(text) => rest = text,
                    None => break,
                },
                None => break,
            }
        }
        (this.uid.is_some() && (sure || !this.cut)).then_some(this)
    }
}

/// What follows `word`.
fn after<'a>(text: &'a [u8], word: &str) -> Option<&'a [u8]> {
    let (head, rest) = text.split_at_checked(word.len())?;
    head.eq_ignore_ascii_case(word.as_bytes()).then_some(rest)
}

fn number(text: &[u8]) -> Option<(u32, &[u8])> {
    let end = text.iter().position(|c| !c.is_ascii_digit())?;
    let (digits, rest) = text.split_at(end);
    Some((str::from_utf8(digits).ok()?.parse().ok()?, rest))
}

/// A list up to the bracket that closes it.
fn list(text: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut open = 1;
    let end = text.iter().position(|c| {
        match c {
            b'(' => open += 1,
            b')' => open -= 1,
            _ => {}
        }
        open == 0 || matches!(c, b'\r' | b'\n')
    })?;
    (open == 0).then(|| (&text[..end], &text[end + 1..]))
}

/// Where a piece starts, its length, and the piece with all that follows. In quotes, a broken subject
/// could go on with a line that looks like an answer, so nothing after it could be trusted.
fn length(text: &[u8]) -> Option<(u32, usize, &[u8])> {
    let end = text.iter().position(|c| *c == b']')?;
    let mut rest = &text[end + 1..];
    let mut origin = 0;
    if let Some(text) = after(rest, "<") {
        (origin, rest) = number(text)?;
        rest = after(rest, ">")?;
    }
    if let Some(rest) = after(rest, " NIL").or(after(rest, " \"\"")) {
        return Some((origin, 0, rest));
    }
    let (length, rest) = number(after(rest, " {")?)?;
    Some((origin, length as usize, after(rest, "}\r\n")?))
}

/// A message is never left out because its header is unreadable.
fn read(header: &[u8]) -> Header {
    text::header(header).unwrap_or_else(|| Head::unreadable().header)
}

/// The first and last UID of a VANISHED range.
fn bounds(range: &Sequence) -> Result<(u32, u32)> {
    match range {
        Sequence::Single(SeqOrUid::Value(n)) => Ok((n.get(), n.get())),
        Sequence::Range(SeqOrUid::Value(a), SeqOrUid::Value(b)) => {
            Ok((a.min(b).get(), a.max(b).get()))
        }
        _ => Err(Protocol),
    }
}

fn marks(flags: BTreeSet<String>) -> Marks {
    Marks {
        flags,
        ..Marks::default()
    }
}

fn put(head: Head, flags: BTreeSet<String>) -> Item {
    let Head { header, received } = head;
    let Header { sender, subject } = header;
    let text = subject.clone();
    let envelope = Envelope {
        sender,
        subject,
        received,
    };
    Item::Put(text, envelope, marks(flags))
}

fn code_name(code: Option<&Code<'_>>) -> String {
    match code {
        Some(Code::Other(other)) => String::from_utf8_lossy(other.inner()).to_ascii_uppercase(),
        _ => String::new(),
    }
}

/// Whether a refusal only holds for now (RFC 5530).
fn passing(code: Option<&Code<'_>>) -> bool {
    ["UNAVAILABLE", "INUSE", "LIMIT", "SERVERBUG"].contains(&code_name(code).as_str())
}

/// How a command that only reads ended.
fn done(body: &StatusBody<'_>) -> Result<()> {
    match body.kind {
        StatusKind::Ok => Ok(()),
        StatusKind::No => Err(Interrupted),
        StatusKind::Bad => Err(Protocol),
    }
}

/// Never `*`, which also matches the last message when the range is empty.
fn fetch(first: u32, last: u32, header: bool) -> Result<CommandBody<'static>> {
    let uids = SequenceSet::try_from(first..=last).map_err(|_| Protocol)?;
    fetch_set(uids, header)
}

fn fetch_set(sequence_set: SequenceSet, header: bool) -> Result<CommandBody<'static>> {
    let mut items = vec![MessageDataItemName::Uid, MessageDataItemName::Flags];
    if header {
        items.push(MessageDataItemName::InternalDate);
        // Not ENVELOPE, which servers get wrong. A header comes with its length, so nothing in
        // it can pass for an answer.
        let name = |name| AString::try_from(name).map_err(|_| Protocol);
        let names = [name("FROM")?, name("SUBJECT")?];
        items.push(MessageDataItemName::BodyExt {
            section: Some(Section::HeaderFields(None, Vec1::unvalidated(names.into()))),
            partial: Some((0, HEADER.try_into().map_err(|_| Protocol)?)),
            peek: true,
        });
    }
    Ok(command(sequence_set, items))
}

fn command(
    sequence_set: SequenceSet,
    items: Vec<MessageDataItemName<'static>>,
) -> CommandBody<'static> {
    CommandBody::Fetch {
        sequence_set,
        macro_or_item_names: MacroOrMessageDataItemNames::MessageDataItemNames(items),
        uid: true,
        modifiers: Vec::new(),
    }
}

fn at(address: &Address) -> Result<fetch::Part> {
    let numbers = Vec1::try_from(address.clone()).map_err(|_| Protocol)?;
    Ok(fetch::Part(numbers))
}

impl Connection {
    async fn open(tls: &Arc<ClientConfig>, server: &Server, password: &str) -> Result<Self> {
        let mut options = Options::default();
        options.max_response_size = RESPONSE;
        let mut this = Self {
            socket: tls::connect(tls, &server.host, server.port).await?,
            client: Client::new(options),
            tags: 0,
            busy: false,
            patience: ANSWER_LIMIT,
            qresync: false,
            condstore: false,
            moves: false,
            removes: false,
            idles: false,
            selected: None,
            ahead: None,
            seen: None,
        };
        let Event::GreetingReceived { greeting } = this.event().await? else {
            return Err(Protocol);
        };
        match greeting.kind {
            GreetingKind::Ok => {}
            GreetingKind::Bye => return Err(Interrupted),
            // Logged in as somebody, but not by this account's password.
            GreetingKind::PreAuth => return Err(Protocol),
        }
        this.login(&server.user, password).await?;
        // The list changes with the login.
        let offered = this.capabilities().await?;
        this.condstore = offered.contains(&Capability::CondStore);
        this.moves = offered.contains(&Capability::Move);
        this.removes = offered.contains(&Capability::UidPlus);
        this.idles = offered.contains(&Capability::Idle);
        if offered.contains(&Capability::QResync) {
            let qresync = CapabilityEnable::try_from("QRESYNC").map_err(|_| Protocol)?;
            let capabilities = Vec1::from(qresync.clone());
            let mut enabled = false;
            this.run(CommandBody::Enable { capabilities }, |reply| {
                if let Reply::Data(Data::Enabled { capabilities }) = reply {
                    enabled |= capabilities.contains(&qresync);
                }
                Ok(())
            })
            .await?;
            // iCloud says OK without this line. What it then reports is not trusted (ADR-0012),
            // but QRESYNC includes CONDSTORE.
            this.qresync = enabled;
            this.condstore = true;
        }
        Ok(this)
    }

    async fn capabilities(&mut self) -> Result<Vec<Capability<'static>>> {
        let mut offered = Vec::new();
        self.run(CommandBody::Capability, |reply| {
            if let Reply::Data(Data::Capability(list)) = reply {
                offered = list.into_inner();
            }
            Ok(())
        })
        .await?;
        Ok(offered)
    }

    /// AUTHENTICATE PLAIN. A server without it is one that takes no passwords. Any answer that
    /// may mean a wrong password ends in `LoginRefused`, because repeating it can lock the
    /// account at the provider.
    async fn login(&mut self, user: &str, password: &str) -> Result<()> {
        let offered = self.capabilities().await?;
        if !offered.contains(&Capability::Auth(AuthMechanism::Plain)) {
            return Err(LoginRefused);
        }
        // The library does not wipe what it is given.
        let secret = ["", user, password].join("\0").into_bytes();
        let (body, mut secret) = if offered.contains(&Capability::SaslIr) {
            let body = CommandBody::authenticate_with_ir(AuthMechanism::Plain, secret);
            (body, None)
        } else {
            let body = CommandBody::authenticate(AuthMechanism::Plain);
            (body, Some(secret))
        };
        let tag = self.send(body).await?;
        loop {
            let status = match self.event().await? {
                Event::AuthenticateStarted { .. } | Event::DataReceived { .. } => continue,
                Event::AuthenticateContinuationRequestReceived { .. } => {
                    // Asked again, the library would send the password again.
                    let secret = secret.take().ok_or(LoginRefused)?;
                    let answer = AuthenticateData::r#continue(secret);
                    let answered = self.client.set_authenticate_data(answer);
                    answered.map_err(|_| Protocol)?;
                    continue;
                }
                Event::AuthenticateStatusReceived { status, .. }
                | Event::StatusReceived { status } => status,
                _ => return Err(Protocol),
            };
            match status {
                Status::Untagged(_) => {}
                Status::Bye(_) => return Err(Interrupted),
                Status::Tagged(end) if end.tag.as_ref() != tag => return Err(Protocol),
                Status::Tagged(end) => {
                    self.busy = false;
                    return match end.body.kind {
                        StatusKind::Ok => Ok(()),
                        StatusKind::No if passing(end.body.code.as_ref()) => Err(Interrupted),
                        StatusKind::No | StatusKind::Bad => Err(LoginRefused),
                    };
                }
            }
        }
    }

    async fn event(&mut self) -> std::result::Result<Event, Broken> {
        loop {
            if let Some(event) = self.step().await? {
                return Ok(event);
            }
            let filled = timeout(self.patience, self.fill()).await;
            filled.map_err(|_| Interrupted)??;
        }
    }

    /// Sends what is queued, and takes the next event out of what was read. `None` if that needs
    /// more input. Dropping this can leave half a command at the server.
    async fn step(&mut self) -> std::result::Result<Option<Event>, Broken> {
        loop {
            match self.client.next() {
                Ok(event) => return Ok(Some(event)),
                Err(Interrupt::Io(Io::Output(bytes))) => {
                    let sent = self.socket.write_all(&bytes).await;
                    sent.map_err(|_| Interrupted)?;
                    // TLS can hold back what the socket did not take at once.
                    self.socket.flush().await.map_err(|_| Interrupted)?;
                }
                Err(Interrupt::Io(Io::NeedMoreInput)) => return Ok(None),
                Err(Interrupt::Error(
                    Error::MalformedMessage { discarded_bytes }
                    | Error::ResponseTooLong { discarded_bytes },
                )) => return Err(Broken::Rejected(discarded_bytes)),
                Err(Interrupt::Error(_)) => return Err(Protocol.into()),
            }
        }
    }

    /// Waits for input. Dropping this loses nothing.
    async fn fill(&mut self) -> Result<()> {
        let mut bytes = [0; 4096];
        match self.socket.read(&mut bytes).await {
            Ok(0) | Err(_) => Err(Interrupted),
            Ok(n) => {
                self.client.enqueue_input(&bytes[..n]);
                Ok(())
            }
        }
    }

    /// The next thing that matters during IDLE, or `None` if `stop` ends first. Then nothing is
    /// lost, and IDLE goes on.
    async fn hear(
        &mut self,
        tag: &str,
        mut stop: Pin<&mut (impl Future<Output = ()> + Send)>,
    ) -> Result<Option<Heard>> {
        loop {
            let event = match self.step().await {
                Ok(Some(event)) => event,
                Ok(None) => match unless(stop.as_mut(), self.fill()).await {
                    Some(read) => {
                        read?;
                        continue;
                    }
                    None => return Ok(None),
                },
                // A server that writes something odd would otherwise report without end.
                Err(Broken::Rejected(_)) => continue,
                Err(broken) => return Err(broken.into()),
            };
            let exists = self.selected.as_ref().map(|selected| selected.exists);
            match event {
                Event::IdleAccepted { .. } => return Ok(Some(Heard::Accepted)),
                // Also if it accepted before, and ends without being asked.
                Event::IdleRejected { .. } => {
                    self.busy = false;
                    self.idles = false;
                    return Ok(Some(Heard::Ended));
                }
                Event::DataReceived { data } => match data {
                    // Some servers repeat the number.
                    Data::Exists(n) if Some(n) == exists => {}
                    Data::Exists(_)
                    | Data::Expunge(_)
                    | Data::Vanished { .. }
                    | Data::Fetch { .. } => return Ok(Some(Heard::News)),
                    _ => {}
                },
                Event::StatusReceived { status } => match status {
                    // Often only a sign of life.
                    Status::Untagged(_) => {}
                    Status::Tagged(end) if end.tag.as_ref() == tag => {
                        self.busy = false;
                        return Ok(Some(Heard::Ended));
                    }
                    Status::Tagged(_) => return Err(Protocol),
                    Status::Bye(_) => return Err(Interrupted),
                },
                Event::IdleCommandSent { .. } | Event::IdleDoneSent { .. } => {}
                _ => return Err(Protocol),
            }
        }
    }

    /// Opens the inbox and starts IDLE there. Returns if there is something new already, and the
    /// tag of IDLE if that runs.
    async fn idle(&mut self) -> Result<(bool, Option<String>)> {
        self.select(INBOX, None).await?;
        // The server reports only what comes after this, so what came between the last look and now
        // would wait for the next one.
        if self.selected.as_ref().map(Selected::look) != self.seen {
            return Ok((true, None));
        }
        let tag = self.send(CommandBody::Idle).await?;
        let mut news = false;
        // The library ignores a DONE before the server has accepted.
        while let Some(heard) = self.hear(&tag, pin!(pending())).await? {
            match heard {
                Heard::News => news = true,
                Heard::Accepted => return Ok((news, Some(tag))),
                Heard::Ended => break,
            }
        }
        Ok((news, None))
    }

    /// Ends IDLE. True if there was something new meanwhile.
    async fn leave(&mut self, tag: &str) -> Result<bool> {
        self.client.set_idle_done().ok_or(Protocol)?;
        let mut news = false;
        while let Some(heard) = self.hear(tag, pin!(pending())).await? {
            match heard {
                Heard::News => news = true,
                Heard::Ended => return Ok(news),
                Heard::Accepted => break,
            }
        }
        Err(Protocol)
    }

    /// True once something is new in the inbox since it was last read, and false once `stop` ends.
    async fn listen(
        &mut self,
        mut stop: Pin<&mut (impl Future<Output = ()> + Send)>,
    ) -> Result<bool> {
        let began = timeout(CONNECT_LIMIT, self.idle()).await;
        let (mut news, mut tag) = began.map_err(|_| Interrupted)??;
        while let (false, Some(running)) = (news, &tag) {
            match self.hear(running, stop.as_mut()).await? {
                Some(Heard::News) => news = true,
                Some(Heard::Ended) => tag = None,
                Some(Heard::Accepted) => return Err(Protocol),
                None => break,
            }
        }
        match tag {
            Some(tag) => {
                let left = timeout(LEAVE_LIMIT, self.leave(&tag)).await;
                news |= left.map_err(|_| Interrupted)??;
            }
            None if !news => stop.await,
            None => {}
        }
        Ok(news)
    }

    /// Queues a command. Its bytes leave with the first `reply`.
    async fn send(&mut self, body: CommandBody<'static>) -> Result<String> {
        // It goes before the rest of a scan. What is still on its way for that is dropped, and the
        // scan asks for it again, because its position is before it.
        if let Some(tag) = self.ahead.as_mut().and_then(|ahead| ahead.fetch.take()) {
            while !matches!(self.reply(&tag).await?, Reply::End(_)) {}
        }
        if self.busy {
            return Err(Interrupted);
        }
        self.tags += 1;
        let tag = format!("A{}", self.tags);
        self.client.enqueue_command(Command {
            tag: tag.clone().try_into().map_err(|_| Protocol)?,
            body,
        });
        self.busy = true;
        Ok(tag)
    }

    async fn reply(&mut self, tag: &str) -> Result<Reply> {
        loop {
            let event = match self.event().await {
                Err(Broken::Rejected(answer)) => {
                    let answer = answer.declassify();
                    // Names every flag in the folder, and one of them is enough to break it. It
                    // is not used.
                    if after(answer, "* FLAGS (").is_some() {
                        continue;
                    }
                    return Message::salvage(answer).map(Reply::Message).ok_or(Protocol);
                }
                event => event?,
            };
            match event {
                Event::CommandSent { .. } => {}
                Event::DataReceived {
                    data: Data::Fetch { items, .. },
                } => return Ok(Reply::Message(Message::new(items))),
                Event::DataReceived { data } => {
                    if let Some(selected) = &mut self.selected {
                        // Only removals from the original selection can shorten its list.
                        match &data {
                            Data::Expunge(n) if n.get() <= selected.exists => selected.exists -= 1,
                            Data::Vanished {
                                earlier: false,
                                known_uids,
                            } => {
                                for range in known_uids.0.as_ref() {
                                    let (a, b) = bounds(range)?;
                                    let end = b.min(selected.next - 1) + 1;
                                    selected.exists =
                                        selected.exists.saturating_sub(end.saturating_sub(a));
                                }
                            }
                            _ => {}
                        }
                    }
                    return Ok(Reply::Data(data));
                }
                Event::StatusReceived { status } => match status {
                    Status::Untagged(body) => {
                        if let Some(code) = body.code {
                            return Ok(Reply::Code(code));
                        }
                    }
                    Status::Tagged(end) if end.tag.as_ref() == tag => {
                        self.busy = false;
                        return Ok(Reply::End(end.body));
                    }
                    Status::Tagged(_) => return Err(Protocol),
                    Status::Bye(_) => return Err(Interrupted),
                },
                // The server heard how long a message is, and does not want it.
                Event::CommandRejected {
                    status: Status::Tagged(end),
                    ..
                } if end.tag.as_ref() == tag => {
                    self.busy = false;
                    return Ok(Reply::End(end.body));
                }
                _ => return Err(Protocol),
            }
        }
    }

    /// Runs a command that only reads.
    async fn run(
        &mut self,
        body: CommandBody<'static>,
        each: impl FnMut(Reply) -> Result<()>,
    ) -> Result<()> {
        done(&self.ended(body, each).await?)
    }

    /// Runs a command and returns how it ended.
    async fn ended(
        &mut self,
        body: CommandBody<'static>,
        mut each: impl FnMut(Reply) -> Result<()>,
    ) -> Result<StatusBody<'static>> {
        let tag = self.send(body).await?;
        loop {
            match self.reply(&tag).await? {
                Reply::End(end) => return Ok(end),
                reply => each(reply)?,
            }
        }
    }

    /// Opens a folder. With `since`, returns what QRESYNC reports about the messages below
    /// `since.next`, and every deletion.
    async fn select(&mut self, folder: &str, since: Option<Spot>) -> Result<Vec<(u32, Item)>> {
        let resync = since.filter(|spot| self.qresync && spot.modseq > 0);
        let mut parameters = Vec::new();
        if let Some(spot) = resync {
            parameters.push(SelectParameter::QResync {
                uid_validity: spot.epoch.try_into().map_err(|_| Expired)?,
                mod_sequence_value: spot.modseq.try_into().map_err(|_| Expired)?,
                known_uids: None,
                seq_match_data: None,
            });
        } else if self.condstore && !self.qresync {
            // This also turns CONDSTORE on (RFC 7162 §3.1).
            parameters.push(SelectParameter::CondStore);
        }
        let mailbox = Name::try_from(folder.to_owned()).map_err(|_| AccessLost)?;
        let select = CommandBody::Select {
            mailbox,
            parameters,
        };
        let tag = self.send(select).await?;
        self.selected = None;
        self.ahead = None;
        let (mut epoch, mut next, mut modseq, mut permanent) = (None, None, 0, None);
        let mut exists = None;
        let mut report = BTreeMap::new();
        let end = loop {
            match self.reply(&tag).await? {
                Reply::Code(Code::UidValidity(n)) => epoch = Some(n.get()),
                Reply::Code(Code::UidNext(n)) => next = Some(n.get()),
                Reply::Code(Code::HighestModSeq(n)) if self.condstore => modseq = n.get(),
                Reply::Code(Code::PermanentFlags(list)) => {
                    let any = list.contains(&FlagPerm::Asterisk);
                    let known = names(list.iter().filter_map(|flag| match flag {
                        FlagPerm::Flag(flag) => Some(flag.to_string()),
                        FlagPerm::Asterisk => None,
                    }));
                    permanent = Some((known, any));
                }
                Reply::Code(_) => {}
                Reply::Data(Data::Exists(n)) => exists = Some(n),
                Reply::Data(Data::Vanished { known_uids, .. }) if resync.is_some() => {
                    for range in known_uids.0.as_ref() {
                        let (a, b) = bounds(range)?;
                        // A server without the history may name every UID that is not in use.
                        if (b - a) as usize >= HELD - report.len().min(HELD) {
                            return Err(Expired);
                        }
                        report.extend((a..=b).map(|uid| (uid, Item::Gone)));
                    }
                }
                Reply::Message(message) => {
                    let Some(spot) = resync else { continue };
                    let uid = message.uid.ok_or(Protocol)?;
                    let flags = match message.flags {
                        // The stored ones stay.
                        None if message.cut => continue,
                        flags => flags.ok_or(Protocol)?,
                    };
                    // Newer messages are fetched with their text.
                    if uid < spot.next && !matches!(report.get(&uid), Some(Item::Gone)) {
                        report.insert(uid, Item::Mark(marks(flags)));
                    }
                    if report.len() > HELD {
                        return Err(Expired);
                    }
                }
                Reply::Data(_) => {}
                Reply::End(end) => break end,
            }
        };
        match end.kind {
            StatusKind::Ok => {}
            StatusKind::Bad => return Err(Protocol),
            StatusKind::No if passing(end.code.as_ref()) => return Err(Interrupted),
            StatusKind::No => return Err(AccessLost),
        }
        self.selected = Some(Selected {
            folder: folder.to_owned(),
            epoch: epoch.ok_or(Protocol)?,
            modseq,
            next: next.ok_or(Protocol)?,
            exists: exists.ok_or(Protocol)?,
            writable: end.code != Some(Code::ReadOnly),
            permanent,
        });
        Ok(report.into_iter().collect())
    }

    /// The flags below `at.next` that changed after `at.modseq`. `None` if there are too many
    /// to hold, which a comparison does not have to.
    async fn changed(&mut self, at: Spot) -> Result<Option<Vec<(u32, Item)>>> {
        let since = at.modseq.try_into().map_err(|_| Protocol)?;
        let mut command = fetch(1, at.next - 1, false)?;
        if let CommandBody::Fetch { modifiers, .. } = &mut command {
            modifiers.push(FetchModifier::ChangedSince(since));
        }
        let mut report = BTreeMap::new();
        self.run(command, |reply| {
            if let Reply::Message(message) = reply
                // Without a UID it is a change made just now. It has a later modseq.
                && let (Some(uid), Some(flags)) = (message.uid, message.flags)
                && uid < at.next
                && report.len() <= HELD
            {
                report.insert(uid, Item::Mark(marks(flags)));
            }
            Ok(())
        })
        .await?;
        Ok((report.len() <= HELD).then(|| report.into_iter().collect()))
    }

    /// Reads the list up to the next message that has its turn.
    async fn advance(&mut self, listing: &mut Listing, end: u32) -> Result<()> {
        while listing.held.is_none()
            && let Some(tag) = &listing.tag
        {
            match self.reply(tag).await? {
                Reply::Message(message) => {
                    match (message.uid, message.flags) {
                        // Newer than the position.
                        (Some(uid), _) if uid >= end => {}
                        (Some(uid), flags)
                            if uid > listing.last && (flags.is_some() || message.cut) =>
                        {
                            listing.last = uid;
                            listing.named += 1;
                            listing.held = Some((uid, flags));
                        }
                        // Out of turn, so the server reports a change made just now. Its own
                        // turn may already be over, or it took the turn of those before it.
                        (uid, _) => {
                            listing.stale = true;
                            if let Some(uid) = uid {
                                listing.named += 1;
                                listing.gone.remove(&uid);
                            }
                        }
                    }
                }
                Reply::End(end) => {
                    done(&end)?;
                    listing.tag = None;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Compares the next stored messages with the server's list. `None` once both have ended.
    /// Changed flags are returned at once. Deletions wait in `ahead` until the list is complete,
    /// so that an answer that was cut short does not look like an empty folder.
    async fn compare(
        &mut self,
        ahead: &mut Ahead,
        stored: &[(String, Marks)],
        limit: usize,
    ) -> Result<Option<Batch>> {
        let (epoch, end) = (ahead.at.epoch, ahead.at.next);
        let mut listing = match std::mem::replace(&mut ahead.comparison, Comparison::None) {
            Comparison::Running(listing) => listing,
            _ => Listing {
                began: since_1970().as_secs(),
                tag: match end {
                    1 => None,
                    _ => Some(self.send(fetch(1, end - 1, false)?).await?),
                },
                held: None,
                last: 0,
                named: 0,
                stored: 0,
                gone: BTreeSet::new(),
                missing: BTreeMap::new(),
                stale: false,
            },
        };
        let mut changes = Vec::new();
        let mut after = None;
        for (key, known) in stored {
            // A row from another epoch cannot be compared.
            let [_, uid] = uid(key).filter(|[e, _]| *e == epoch).ok_or(Expired)?;
            loop {
                self.advance(&mut listing, end).await?;
                match listing.held.take() {
                    Some((named, flags)) if named < uid => {
                        listing.missing.insert(named, flags.unwrap_or_default());
                    }
                    Some((named, flags)) if named == uid => {
                        if let Some(flags) = flags.filter(|flags| *flags != known.flags) {
                            changes.push((key.clone(), Item::Mark(marks(flags))));
                        }
                        break;
                    }
                    later => {
                        listing.held = later;
                        listing.gone.insert(uid);
                        break;
                    }
                }
            }
            listing.stored += 1;
            if listing.gone.len() + listing.missing.len() > HELD {
                return Err(Expired);
            }
            after = Some(key.clone());
            if changes.len() == limit {
                break;
            }
        }
        if let Some(after) = after {
            ahead.comparison = Comparison::Running(listing);
            let cursor = ahead.at.token();
            let coverage = Coverage::Compare { cursor, after };
            return Ok(Some(Batch { coverage, changes }));
        }
        loop {
            self.advance(&mut listing, end).await?;
            let Some((named, flags)) = listing.held.take() else {
                break;
            };
            listing.missing.insert(named, flags.unwrap_or_default());
            if listing.missing.len() > HELD {
                return Err(Expired);
            }
        }
        let selected = self.selected.as_ref().ok_or(Interrupted)?;
        // The server ended its list with OK, but left out messages it says it has.
        if listing.named < selected.exists {
            return Err(Protocol);
        }
        ahead.check_count = false;
        ahead.settled = Some(Spot {
            // The list is newer than this.
            modseq: selected.modseq,
            count: listing.stored - listing.gone.len() as u32 + listing.missing.len() as u32,
            compared: if listing.stale { 0 } else { listing.began },
            ..ahead.at
        });
        let gone: Vec<_> = listing.gone.into_iter().map(|u| (u, Item::Gone)).collect();
        ahead.report = gone.into_iter();
        ahead.missing = listing.missing;
        Ok(None)
    }

    async fn page(
        &mut self,
        folder: &str,
        at: Option<Spot>,
        way: Way<'_>,
        limit: usize,
    ) -> Result<Batch> {
        let here = self.selected.as_ref().is_some_and(|s| s.folder == folder);
        let fits = |ahead: &mut Ahead| here && Some(ahead.at) == at;
        let mut ahead = match self.ahead.take_if(fits) {
            Some(ahead) => ahead,
            // The list it would continue is gone.
            None if matches!(way, Way::Compare(_)) => return Err(Interrupted),
            None => self.start(folder, at, &way).await?,
        };
        if let Way::Compare(stored) = way
            && let Some(batch) = self.compare(&mut ahead, stored, limit).await?
        {
            self.ahead = Some(ahead);
            return Ok(batch);
        }
        let epoch = ahead.at.epoch;
        let named = |changes: Vec<(u32, Item)>| {
            let named = changes
                .into_iter()
                .map(|(uid, item)| (id(epoch, uid), item));
            named.collect()
        };

        let mut changes: Vec<_> = ahead.report.by_ref().take(limit).collect();
        if changes.is_empty() && !ahead.missing.is_empty() {
            let mut wanted = std::mem::take(&mut ahead.missing);
            if let Some((&rest, _)) = wanted.iter().nth(limit) {
                ahead.missing = wanted.split_off(&rest);
            }
            changes = self.texts(wanted).await?;
        }
        let split = ahead.report.len() > 0 || !ahead.missing.is_empty();
        if let Some(settled) = ahead.settled.take_if(|_| !split) {
            ahead.at = settled;
        }
        // The last flags page may still need a comparison, even with no new mail.
        if split || (!changes.is_empty() && ahead.at.next < ahead.end) {
            let cursor = ahead.at.token();
            self.ahead = Some(ahead);
            let coverage = Coverage::Delta { cursor, more: true };
            let changes = named(changes);
            return Ok(Batch { coverage, changes });
        }

        while changes.len() < limit {
            let Some(tag) = &ahead.fetch else {
                if ahead.at.next >= ahead.end {
                    break;
                }
                let part = ahead.parts.range(ahead.at.next..ahead.end).next();
                ahead.until = part.map_or(ahead.end, |last| last + 1);
                let part = fetch(ahead.at.next, ahead.until - 1, true)?;
                ahead.fetch = Some(self.send(part).await?);
                continue;
            };
            match self.reply(tag).await? {
                Reply::Message(mut message) => {
                    let new = |uid: &u32| (ahead.at.next..ahead.until).contains(uid);
                    let head = match message.head() {
                        Some(head) => head,
                        None if message.cut && message.uid.as_ref().is_some_and(new) => {
                            Head::unreadable()
                        }
                        // The server reports a change made just now. The next poll finds it,
                        // because `at` is older.
                        None => continue,
                    };
                    let uid = message.uid.ok_or(Protocol)?;
                    let none = message.cut.then(BTreeSet::new);
                    let flags = message.flags.or(none).ok_or(Protocol)?;
                    // The position is the last UID, so nothing may come after it out of order.
                    if uid < ahead.at.next || uid >= ahead.until {
                        return Err(Protocol);
                    }
                    ahead.at.next = uid + 1;
                    if ahead.count_new {
                        ahead.at.count = ahead.at.count.saturating_add(1);
                    }
                    changes.push((uid, put(head, flags)));
                }
                Reply::End(end) => {
                    done(&end)?;
                    ahead.fetch = None;
                    ahead.at.next = ahead.until;
                }
                _ => {}
            }
        }
        let changes = named(changes);
        let more = ahead.fetch.is_some() || ahead.at.next < ahead.end;
        let exists = self.selected.as_ref().ok_or(Interrupted)?.exists;
        let due = match ahead.comparison {
            Comparison::Due => true,
            _ => ahead.check_count && exists != ahead.at.count,
        };
        let cursor = ahead.at.token();
        let after = String::new();
        let (coverage, more) = match (way, more) {
            (Way::Scan, true) => (Coverage::Part(cursor), true),
            (Way::Scan, false) => (Coverage::Full(cursor), false),
            (_, false) if due => (Coverage::Compare { cursor, after }, true),
            (_, more) => (Coverage::Delta { cursor, more }, more),
        };
        self.ahead = more.then_some(ahead);
        Ok(Batch { coverage, changes })
    }

    /// Fetches messages that a list named with these flags. The server may still not send one,
    /// but none is left out.
    async fn texts(&mut self, wanted: BTreeMap<u32, BTreeSet<String>>) -> Result<Vec<(u32, Item)>> {
        let uids: Vec<_> = wanted.keys().copied().collect();
        let set = SequenceSet::try_from(uids.as_slice()).map_err(|_| Protocol)?;
        let unread = |(uid, flags)| (uid, (Head::unreadable(), flags));
        let mut found: BTreeMap<_, _> = wanted.into_iter().map(unread).collect();
        self.run(fetch_set(set, true)?, |reply| {
            if let Reply::Message(mut message) = reply
                && let Some(read) = message.head()
            {
                let uid = message.uid.ok_or(Protocol)?;
                let (head, flags) = found.get_mut(&uid).ok_or(Protocol)?;
                *head = read;
                if !message.cut || message.flags.is_some() {
                    *flags = message.flags.ok_or(Protocol)?;
                }
            }
            Ok(())
        })
        .await?;
        let put = |(uid, (head, flags))| (uid, put(head, flags));
        Ok(found.into_iter().map(put).collect())
    }

    /// Opens the folder at a position, or at its beginning.
    async fn start(&mut self, folder: &str, at: Option<Spot>, way: &Way<'_>) -> Result<Ahead> {
        let since = at.filter(|_| !matches!(way, Way::Scan));
        let mut report = self.select(folder, since).await?;
        let selected = self.selected.as_ref().ok_or(Interrupted)?;
        let (epoch, modseq, end) = (selected.epoch, selected.modseq, selected.next);
        if folder == INBOX {
            self.seen = Some(selected.look());
        }
        // QRESYNC reports deletions. Otherwise the messages are counted.
        let count_new = !(self.qresync && modseq > 0);
        let exists = selected.exists;
        let now = since_1970().as_secs();
        let at = at.unwrap_or(Spot {
            epoch,
            modseq,
            next: 1,
            count: 0,
            // With CONDSTORE, what changes during the scan shows in the modseq and the number.
            compared: if count_new && modseq > 0 { now } else { 0 },
        });
        let mut known = at.epoch == epoch && at.next <= end;
        if self.qresync {
            // A position from before QRESYNC came or went has nothing to compare with, and a
            // counted one may still miss deletions that the server will not report again.
            known &= at.modseq <= modseq && (at.modseq == 0) == (modseq == 0);
            known &= count_new || (at.count, at.compared) == (0, 0);
        }
        if !known {
            return Err(Expired);
        }
        let check_count = count_new && since.is_some();
        // Also if the clock was set back.
        let age = now.checked_sub(at.compared).map(Duration::from_secs);
        let old = |limit| age.is_none_or(|age| age >= limit);
        // Whether only a comparison shows which flags changed since `at.modseq`.
        let mut blind = false;
        let due = check_count
            && match way {
                Way::Delta { every } if modseq == 0 => old(*every),
                _ if at.modseq > 0 && at.modseq < modseq && at.next > 1 => {
                    let changed = self.changed(at).await?;
                    blind = changed.is_none();
                    report = changed.unwrap_or_default();
                    blind || old(COMPARE_ANYWAY)
                }
                _ => {
                    // The modseq gets lower if the message that had it was deleted.
                    blind = at.modseq == 0 || at.modseq > modseq;
                    blind || old(COMPARE_ANYWAY)
                }
            };
        let parts = match way {
            Way::Scan => self.parts(exists).await?,
            _ => BTreeSet::new(),
        };
        Ok(Ahead {
            at,
            report: report.into_iter(),
            missing: BTreeMap::new(),
            // A scan's cursor dates from its start, and a comparison that stands in for the
            // report has to end first.
            settled: since.filter(|_| !blind).map(|_| Spot { modseq, ..at }),
            end,
            fetch: None,
            until: end,
            parts,
            count_new,
            check_count,
            comparison: if due {
                Comparison::Due
            } else {
                Comparison::None
            },
        })
    }

    /// The UID of every message that ends a part of a scan. Not worked out from the highest UID,
    /// because there can be any number of gaps, and at any place.
    async fn parts(&mut self, exists: u32) -> Result<BTreeSet<u32>> {
        // Some servers refuse a command of more than 8 KB.
        let size = PART.max(exists / 1000 + 1);
        let last: Vec<_> = (1..exists.div_ceil(size)).map(|n| n * size).collect();
        let mut found = BTreeSet::new();
        if last.is_empty() {
            return Ok(found);
        }
        let numbers = SequenceSet::try_from(last.as_slice()).map_err(|_| Protocol)?;
        let mut command = command(numbers, vec![MessageDataItemName::Uid]);
        if let CommandBody::Fetch { uid, .. } = &mut command {
            *uid = false;
        }
        let each = |reply| {
            if let Reply::Message(message) = reply {
                found.extend(message.uid);
            }
            Ok(())
        };
        // Without some of them, or all, the parts are only longer.
        self.ended(command, each).await?;
        Ok(found)
    }

    /// A piece of a message, or of a section of it. Without a section also the size of the message.
    /// Empty if there is no such section, and `None` if the message is gone.
    async fn section(
        &mut self,
        wanted: u32,
        section: Option<Section<'static>>,
        from: u32,
        limit: u32,
    ) -> Result<Option<(Vec<u8>, Option<u32>)>> {
        let whole = section.is_none();
        let header = matches!(section, Some(Section::Mime(_)));
        let mut items = vec![MessageDataItemName::Uid];
        if whole {
            items.push(MessageDataItemName::Rfc822Size);
        }
        items.push(MessageDataItemName::BodyExt {
            section,
            partial: Some((from, limit.try_into().map_err(|_| Protocol)?)),
            peek: true,
        });
        let set = SequenceSet::try_from(wanted..=wanted).map_err(|_| Protocol)?;
        let mut found = None;
        let each = |reply| {
            // Others only say that something changed, which the next round finds out.
            if let Reply::Message(message) = reply
                && message.uid == Some(wanted)
            {
                let piece = match whole {
                    true => message.body.map(|body| (from, body)),
                    false => message.part,
                };
                if let Some((start, piece)) = piece {
                    // From another place, the file would be put together wrongly.
                    if start != from || piece.len() > limit as usize {
                        return Err(Protocol);
                    }
                    found = Some((piece, message.size));
                }
            }
            Ok(())
        };
        let end = self.ended(command(set, items), each).await?;
        // Gmail refuses to tell about a part that does not exist, where others send nothing.
        if header && end.kind == StatusKind::No && !passing(end.code.as_ref()) {
            return Ok(Some((Vec::new(), None)));
        }
        done(&end)?;
        Ok(found)
    }

    async fn ensure(&mut self, folder: &str, epoch: u32) -> Result<&Selected> {
        if self.selected.as_ref().is_none_or(|s| s.folder != folder) {
            self.select(folder, None).await?;
        }
        let selected = self.selected.as_ref().ok_or(Interrupted)?;
        // The UID would name another message.
        (selected.epoch == epoch).then_some(selected).ok_or(Expired)
    }

    async fn store(&mut self, folder: &str, uid: [u32; 2], change: &Mutation) -> Written {
        let [epoch, uid] = uid;
        let Some(flag) = flag(&change.flag) else {
            return Written::Refused(Refusal::Invalid);
        };
        match self.ensure(folder, epoch).await {
            Err(failure) => return Written::NotSent(failure),
            Ok(selected) if !selected.writable => return Written::Refused(Refusal::Forbidden),
            Ok(selected) => {
                if let Some((known, any)) = &selected.permanent {
                    let keyword = matches!(flag, Flag::Keyword(_));
                    if !known.contains(&change.flag) && !(*any && keyword) {
                        return Written::Refused(Refusal::Unsupported);
                    }
                }
            }
        }
        let Ok(sequence_set) = SequenceSet::try_from(uid) else {
            return Written::Refused(Refusal::Invalid);
        };
        let store = CommandBody::Store {
            sequence_set,
            kind: if change.on {
                StoreType::Add
            } else {
                StoreType::Remove
            },
            // The answer has to show the flag. OK alone also comes for a message that is gone.
            response: StoreResponse::Answer,
            flags: vec![flag],
            uid: true,
            modifiers: Vec::new(),
        };
        let tag = match self.send(store).await {
            Ok(tag) => tag,
            Err(failure) => return Written::NotSent(failure),
        };
        let mut shown = false;
        loop {
            match self.reply(&tag).await {
                Err(_) => return Written::Unknown,
                Ok(Reply::Message(message)) => {
                    if let (Some(n), Some(flags)) = (message.uid, message.flags)
                        && n == uid
                    {
                        shown = flags.contains(&change.flag) == change.on;
                    }
                }
                Ok(Reply::End(end)) => {
                    return match (end.kind, code_name(end.code.as_ref()).as_str()) {
                        (StatusKind::Ok, _) if shown => Written::Done,
                        (StatusKind::Bad, _) => Written::Refused(Refusal::Invalid),
                        (StatusKind::No, "NOPERM") => Written::Refused(Refusal::Forbidden),
                        _ => Written::Unknown,
                    };
                }
                Ok(_) => {}
            }
        }
    }

    /// Whether a folder has a message with this Message-ID.
    async fn has(&mut self, folder: &str, id: &str) -> Result<bool> {
        // Anew, because the copy may have arrived after the folder was opened.
        self.select(folder, None).await?;
        let name = "Message-ID".try_into().map_err(|_| Protocol)?;
        let id = id.to_owned().try_into().map_err(|_| Protocol)?;
        let key = SearchKey::Header(name, id);
        let mut found = false;
        let each = |reply| {
            found |= matches!(reply, Reply::Data(Data::Search(uids, _)) if !uids.is_empty());
            Ok(())
        };
        self.run(CommandBody::search(None, key.into(), true), each)
            .await?;
        Ok(found)
    }

    /// Adds a message that counts as read. False if the server does not take it.
    async fn append(&mut self, folder: &str, message: &[u8]) -> Result<bool> {
        let mailbox = Name::try_from(folder.to_owned());
        let (Ok(mailbox), Ok(message)) = (mailbox, message.to_vec().try_into()) else {
            return Ok(false);
        };
        let append = CommandBody::Append {
            mailbox,
            flags: vec![Flag::Seen],
            date: None,
            message: LiteralOrLiteral8::Literal(message),
        };
        // The end of the message can still be on its way after all of it was handed over, and that
        // looks like silence.
        self.patience = CALL_LIMIT;
        let end = self.end(append).await?;
        self.patience = ANSWER_LIMIT;
        match end.kind {
            StatusKind::No if passing(end.code.as_ref()) => Err(Interrupted),
            kind => Ok(kind == StatusKind::Ok),
        }
    }

    /// Makes the archive. The move itself was not sent yet, so any error leaves it as it was.
    async fn create(&mut self, folder: &str) -> std::result::Result<(), Written> {
        let refused = Err(Written::Refused(Refusal::Unsupported));
        let Ok(mailbox) = Name::try_from(folder.to_owned()) else {
            return refused;
        };
        let end = |end: Result<StatusBody<'static>>| end.map_err(Written::NotSent);
        let body = CommandBody::Create {
            mailbox: mailbox.clone(),
        };
        let created = end(self.end(body).await)?;
        let there = code_name(created.code.as_ref()) == "ALREADYEXISTS";
        if created.kind != StatusKind::Ok && !there {
            return refused;
        }
        // Many programs show only these folders. If the server refuses that, moving still works.
        end(self.end(CommandBody::Subscribe { mailbox }).await)?;
        Ok(())
    }

    /// Runs a command of which only the outcome matters.
    async fn end(&mut self, body: CommandBody<'static>) -> Result<StatusBody<'static>> {
        self.ended(body, |_| Ok(())).await
    }

    /// Marks a message as deleted, or takes the mark off. By itself that removes nothing, but the
    /// next program that tidies the folder does.
    async fn mark_deleted(&mut self, uid: u32, on: bool) -> Result<StatusBody<'static>> {
        let kind = match on {
            true => StoreType::Add,
            false => StoreType::Remove,
        };
        self.end(CommandBody::Store {
            sequence_set: SequenceSet::try_from(uid).map_err(|_| Protocol)?,
            kind,
            response: StoreResponse::Silent,
            flags: vec![Flag::Deleted],
            uid: true,
            modifiers: Vec::new(),
        })
        .await
    }

    /// Removes a message for good. Never with a plain EXPUNGE, which also removes what other
    /// programs have marked. In another folder a message has another ID, so one that somebody
    /// took out of the trash is safe.
    async fn destroy(&mut self, folder: &str, uid: [u32; 2]) -> Written {
        let [epoch, uid] = uid;
        match self.ensure(folder, epoch).await {
            Err(failure) => return Written::NotSent(failure),
            Ok(selected) if !selected.writable => return Written::Refused(Refusal::Forbidden),
            Ok(_) => {}
        }
        let (Ok(sequence_set), Ok(look)) = (SequenceSet::try_from(uid), fetch(uid, uid, false))
        else {
            return Written::Refused(Refusal::Invalid);
        };
        match self.mark_deleted(uid, true).await {
            Ok(end) if end.kind == StatusKind::Ok => {}
            Ok(_) => return Written::Refused(Refusal::Forbidden),
            // It can be marked again.
            Err(failure) => return Written::NotSent(failure),
        }
        match self.end(CommandBody::ExpungeUid { sequence_set }).await {
            Ok(end) if end.kind == StatusKind::Ok => {}
            Ok(_) => {
                // If this is lost too, the mark stays. The message is in the trash either way.
                let _ = self.mark_deleted(uid, false).await;
                return Written::Refused(Refusal::Forbidden);
            }
            Err(_) => return Written::Unknown,
        }
        let mut there = false;
        let each = |reply| {
            there |= matches!(reply, Reply::Message(message) if message.uid == Some(uid));
            Ok(())
        };
        match self.run(look, each).await {
            Ok(_) if !there => Written::Done,
            _ => Written::Unknown,
        }
    }

    async fn transfer(&mut self, folder: &str, uid: [u32; 2], to: &str) -> Written {
        let [epoch, uid] = uid;
        match self.ensure(folder, epoch).await {
            Err(failure) => return Written::NotSent(failure),
            Ok(selected) if !selected.writable => return Written::Refused(Refusal::Forbidden),
            Ok(_) => {}
        }
        let (Ok(sequence_set), Ok(mailbox)) =
            (SequenceSet::try_from(uid), Name::try_from(to.to_owned()))
        else {
            return Written::Refused(Refusal::Invalid);
        };
        let transfer = CommandBody::Move {
            sequence_set,
            mailbox,
            uid: true,
        };
        let tag = match self.send(transfer).await {
            Ok(tag) => tag,
            Err(failure) => return Written::NotSent(failure),
        };
        let mut done = false;
        loop {
            match self.reply(&tag).await {
                Err(_) => return Written::Unknown,
                Ok(Reply::Code(code)) => done |= copied(Some(&code), uid),
                Ok(Reply::End(end)) => {
                    done |= copied(end.code.as_ref(), uid);
                    return match (end.kind, &end.code) {
                        // OK alone also comes if the message was not there any more.
                        (StatusKind::Ok, _) if done => Written::Done,
                        (StatusKind::Bad, _) => Written::Refused(Refusal::Invalid),
                        (StatusKind::No, Some(Code::TryCreate | Code::OverQuota)) => {
                            Written::Refused(Refusal::Unsupported)
                        }
                        (StatusKind::No, code) if code_name(code.as_ref()) == "NOPERM" => {
                            Written::Refused(Refusal::Forbidden)
                        }
                        // The message can have been moved in spite of a NO (RFC 6851 §3.3).
                        _ => Written::Unknown,
                    };
                }
                Ok(_) => {}
            }
        }
    }
}

/// Whether the answer to a move says that this message is in the other folder now.
fn copied(code: Option<&Code<'_>>, uid: u32) -> bool {
    let Some(Code::CopyUid {
        source: UidSet(source),
        ..
    }) = code
    else {
        return false;
    };
    source.as_ref().iter().any(|range| match range {
        UidElement::Single(n) => n.get() == uid,
        // In any order (RFC 4315 §3).
        UidElement::Range(a, b) => {
            let (a, b) = (a.get(), b.get());
            (a.min(b)..=a.max(b)).contains(&uid)
        }
    })
}

/// A folder's name for people. Servers write it in modified UTF-7 (RFC 3501 §5.1.3): `&` begins
/// UTF-16 in base64, up to a `-`. What is not valid stays as it is.
fn readable(name: &str) -> String {
    let (mut text, mut rest) = (String::new(), name);
    while let Some((plain, coded)) = rest.split_once('&') {
        text += plain;
        let part = coded.split_once('-');
        let part = part.and_then(|(part, after)| Some((utf16(part)?, after)));
        let (part, after) = part.unwrap_or_else(|| ("&".to_owned(), coded));
        text += &part;
        rest = after;
    }
    text + rest
}

fn utf16(coded: &str) -> Option<String> {
    const DIGITS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,";
    if coded.is_empty() {
        return Some("&".to_owned());
    }
    let (mut bits, mut held, mut units) = (0, 0, Vec::new());
    for digit in coded.chars() {
        bits = bits << 6 | DIGITS.find(digit)?;
        held += 6;
        if held >= 16 {
            held -= 16;
            units.push((bits >> held) as u16);
            bits &= (1 << held) - 1;
        }
    }
    // What is left only fills up the last digit.
    let whole = held < 6 && bits == 0;
    whole.then(|| String::from_utf16(&units).ok()).flatten()
}

/// What the server says a folder is for (RFC 6154), named as in JMAP.
fn role(attribute: &FlagNameAttribute<'_>) -> Option<String> {
    let name = attribute.to_string().to_ascii_lowercase();
    let name = name.strip_prefix('\\')?;
    let known = [
        "all", "archive", "drafts", "flagged", "junk", "sent", "trash",
    ];
    known.contains(&name).then(|| name.to_owned())
}

fn uid(id: &str) -> Option<[u32; 2]> {
    let (epoch, uid) = id.split_once('/')?;
    let both = [epoch.parse().ok()?, uid.parse().ok()?];
    (!both.contains(&0)).then_some(both)
}

impl Imap {
    /// Opens no connection.
    pub fn new(tls: Arc<ClientConfig>, server: Server, password: Zeroizing<String>) -> Self {
        Self {
            tls,
            server,
            password,
            connection: None,
            places: Vec::new(),
            root: String::new(),
            compare_every: COMPARE_EVERY,
        }
    }

    async fn connect(&mut self) -> Result<&mut Connection> {
        if self.connection.is_none() {
            let opened = Connection::open(&self.tls, &self.server, &self.password).await?;
            self.connection = Some(opened);
        }
        self.connection.as_mut().ok_or(Interrupted)
    }
}

impl Mailbox for Imap {
    async fn folders(&mut self) -> Result<Vec<String>> {
        let list = CommandBody::List {
            reference: "".try_into().map_err(|_| Protocol)?,
            mailbox_wildcard: "*".try_into().map_err(|_| Protocol)?,
        };
        // By name, with the role and what separates it from a folder inside.
        let mut found = BTreeMap::new();
        let each = |reply| {
            let Reply::Data(Data::List {
                items,
                mailbox,
                delimiter,
            }) = reply
            else {
                return Ok(());
            };
            let closed = |item: &FlagNameAttribute<'_>| {
                let name = item.to_string();
                ["\\Noselect", "\\NonExistent"]
                    .iter()
                    .any(|closed| name.eq_ignore_ascii_case(closed))
            };
            if !items.iter().any(closed) {
                // The name as the server writes it, still in modified UTF-7.
                let (name, role) = match mailbox {
                    Name::Inbox => (INBOX.to_owned(), Some("inbox".to_owned())),
                    Name::Other(name) => {
                        let name = String::from_utf8(name.as_ref().to_vec());
                        (name.map_err(|_| Protocol)?, items.iter().find_map(role))
                    }
                };
                found.insert(name, (role, delimiter.map(|d| d.inner())));
            }
            (found.len() <= HELD).then_some(()).ok_or(Protocol)
        };
        // Every round starts here. A connection that died while the computer slept gives no
        // other sign than silence.
        let kept = self.connection.is_some();
        let limit = if kept { CONNECT_LIMIT } else { CALL_LIMIT };
        let listed = timeout(limit, self.connect().await?.run(list, each)).await;
        listed.map_err(|_| Interrupted)??;
        // On some servers every folder is inside the inbox, and a new one has to be too.
        let inside = found.get(INBOX).and_then(|(_, delimiter)| *delimiter);
        let inside = inside.map(|delimiter| format!("{INBOX}{delimiter}"));
        let mut others = found.keys().filter(|name| *name != INBOX).peekable();
        self.root = inside
            .filter(|root| others.peek().is_some() && others.all(|name| name.starts_with(root)))
            .unwrap_or_default();
        let places = found.iter().map(|(name, (role, _))| {
            let place = Place {
                remote: String::new(),
                name: name.clone(),
                role: role.clone(),
            };
            (name.strip_prefix(&*self.root).map(str::to_owned), place)
        });
        self.places = recognize(places.collect());
        // The inbox first. Last the folder that has everything once more, so that it holds up
        // nothing.
        let turn = |role: &Option<String>| match role.as_deref() {
            Some("inbox") => 0,
            Some("all") => 2,
            _ => 1,
        };
        let mut folders: Vec<_> = found.into_iter().collect();
        folders.sort_by_key(|(_, (role, _))| turn(role));
        Ok(folders.into_iter().map(|(name, _)| name).collect())
    }

    async fn mailboxes(&mut self, folder: &str) -> Result<Vec<Place>> {
        let own = self.places.iter().filter(|place| place.name == folder);
        let named = own.map(|place| Place {
            name: label(&readable(&place.name)),
            ..place.clone()
        });
        Ok(named.collect())
    }

    async fn page(&mut self, folder: &str, from: Position<'_>, limit: usize) -> Result<Batch> {
        let every = self.compare_every;
        let (token, way) = match from {
            Position::Start => (None, Way::Scan),
            Position::Resume(token) => (Some(token), Way::Scan),
            Position::Since(cursor) => (Some(cursor), Way::Delta { every }),
            Position::Compare { cursor, stored } => (Some(cursor), Way::Compare(stored)),
        };
        let at = token.map(|token| Spot::parse(token).ok_or(Expired));
        let at = at.transpose()?;
        if limit == 0 {
            return Err(Protocol);
        }
        let connection = self.connect().await?;
        connection.page(folder, at, way, limit).await
    }

    async fn write(&mut self, folder: &str, change: &Mutation) -> Written {
        let Some(uid) = uid(&change.id) else {
            return Written::Refused(Refusal::Invalid);
        };
        match self.connect().await {
            Ok(connection) => connection.store(folder, uid, change).await,
            Err(failure) => Written::NotSent(failure),
        }
    }

    async fn relocate(&mut self, folder: &str, wish: &Move) -> Written {
        let Some(uid) = uid(&wish.id) else {
            return Written::Refused(Refusal::Invalid);
        };
        if wish.to == Goal::Nowhere {
            let trash = match target(&self.places, Goal::Trash) {
                Ok(Some(trash)) => trash.name == folder,
                _ => false,
            };
            return match self.connect().await {
                Ok(connection) if trash && connection.removes => {
                    connection.destroy(folder, uid).await
                }
                Ok(_) => Written::Refused(Refusal::Unsupported),
                Err(failure) => Written::NotSent(failure),
            };
        }
        let to = match target(&self.places, wish.to) {
            Ok(place) => place.map(|place| place.name.clone()),
            Err(unclear) => return unclear,
        };
        let archive = format!("{}{ARCHIVE}", self.root);
        let connection = match self.connect().await {
            Ok(connection) => connection,
            Err(failure) => return Written::NotSent(failure),
        };
        if !connection.moves || to.as_deref() == Some(folder) {
            return Written::Refused(Refusal::Unsupported);
        }
        if let Some(to) = to {
            if wish.to == Goal::Inbox {
                // Or it would arrive marked as deleted, and the next program could remove it.
                if let Err(failure) = connection.ensure(folder, uid[0]).await {
                    return Written::NotSent(failure);
                }
                if let Err(failure) = connection.mark_deleted(uid[1], false).await {
                    return Written::NotSent(failure);
                }
            }
            return connection.transfer(folder, uid, &to).await;
        }
        if let Err(written) = connection.create(&archive).await {
            return written;
        }
        let written = connection.transfer(folder, uid, &archive).await;
        // Until the folders are listed again.
        self.places.push(Place {
            remote: String::new(),
            name: archive,
            role: Some(wish.to.role().to_owned()),
        });
        written
    }

    async fn keep(&mut self, message: &[u8], again: bool) -> Result<bool> {
        let role = |place: &&Place| place.role.as_deref() == Some(SENT);
        let mut sent = self.places.iter().filter(role);
        let (Some(place), None) = (sent.next(), sent.next()) else {
            return Ok(false);
        };
        let folder = place.name.clone();
        let connection = self.connect().await?;
        if let (true, Some(id)) = (again, message_id(message))
            && connection.has(&folder, id).await?
        {
            return Ok(true);
        }
        connection.append(&folder, message).await
    }

    async fn observe(&mut self, folder: &str, id: &str) -> Result<Option<Marks>> {
        let [epoch, wanted] = uid(id).ok_or(Protocol)?;
        let connection = self.connect().await?;
        connection.ensure(folder, epoch).await?;
        let mut found = None;
        let each = |reply| {
            if let Reply::Message(message) = reply
                && message.uid == Some(wanted)
            {
                found = Some(marks(message.flags.ok_or(Protocol)?));
            }
            Ok(())
        };
        connection.run(fetch(wanted, wanted, false)?, each).await?;
        Ok(found)
    }

    // Not the structure first and then the right part. That takes two requests, and the
    // structure has names that servers get wrong as in ENVELOPE.
    async fn bodies(
        &mut self,
        folder: &str,
        ids: &[String],
        limit: u32,
    ) -> Result<Vec<(String, Body)>> {
        let wanted: BTreeMap<u32, &String> = ids
            .iter()
            .map(|id| Some((uid(id)?[1], id)))
            .collect::<Option<_>>()
            .ok_or(Protocol)?;
        let [epoch, _] = ids.first().and_then(|id| uid(id)).ok_or(Protocol)?;
        if ids
            .iter()
            .any(|id| uid(id).is_none_or(|[of, _]| of != epoch))
        {
            return Err(Expired);
        }
        let connection = self.connect().await?;
        connection.ensure(folder, epoch).await?;
        let uids: Vec<_> = wanted.keys().copied().collect();
        let set = SequenceSet::try_from(uids.as_slice()).map_err(|_| Protocol)?;
        let items = vec![
            MessageDataItemName::Uid,
            MessageDataItemName::BodyExt {
                section: None,
                partial: Some((0, limit.try_into().map_err(|_| Protocol)?)),
                peek: true,
            },
        ];
        let mut found = Vec::new();
        let each = |reply| {
            // Others only say that something changed, which the next round finds out.
            if let Reply::Message(message) = reply
                && let Some(mut body) = message.body
                && let Some(id) = message.uid.and_then(|uid| wanted.get(&uid))
            {
                let cut = body.len() >= limit as usize;
                body.truncate(limit as usize);
                found.push(((*id).clone(), Body::Raw(body, cut)));
            }
            Ok(())
        };
        connection.run(command(set, items), each).await?;
        Ok(found)
    }

    // Not from the server's own list of the parts. The library rejects all of it if one name in
    // it is written wrongly (D46).
    async fn files(&mut self, folder: &str, id: &str) -> Result<Option<Vec<File>>> {
        let [epoch, uid] = uid(id).ok_or(Protocol)?;
        let connection = self.connect().await?;
        connection.ensure(folder, epoch).await?;
        let begin = connection.section(uid, None, 0, TEXT_BYTES).await?;
        let Some((begin, size)) = begin else {
            return Ok(None);
        };
        let most = size.ok_or(Protocol)?.into();
        let cut = begin.len() >= TEXT_BYTES as usize;
        let Found {
            mut files,
            mut next,
        } = text::files(&begin, cut).ok_or(Protocol)?;
        // shortcut: one request for each part behind the beginning, so a message with many long
        // files takes a while. Ask for several numbers at once if that shows.
        for _ in 0..ATTACHMENTS {
            let Some(address) = next.pop().filter(|_| files.len() < ATTACHMENTS) else {
                break;
            };
            let section = Section::Mime(at(&address)?);
            let header = connection.section(uid, Some(section), 0, HEADER).await?;
            let Some((header, _)) = header else {
                return Ok(None);
            };
            // There is no such part, so the level ends.
            if header.is_empty() {
                continue;
            }
            next.extend(text::beside(&address));
            match text::behind(&header, address.clone()) {
                Behind::File(file) => files.push(file),
                Behind::Group => next.push([address, vec![NonZeroU32::MIN]].concat()),
                Behind::Unnamed => {}
            }
        }
        let file = |text::Listed {
                        attachment,
                        part,
                        cid,
                    }| File {
            attachment,
            cid,
            part: part.token(),
            most,
        };
        Ok(Some(files.into_iter().map(file).collect()))
    }

    async fn piece(
        &mut self,
        folder: &str,
        id: &str,
        part: &str,
        from: u64,
    ) -> Result<Option<Piece>> {
        let [epoch, uid] = uid(id).ok_or(Protocol)?;
        let part = Part::parse(part).ok_or(Protocol)?;
        let start = u32::try_from(from).map_err(|_| Protocol)?;
        let section = Section::Part(at(&part.address)?);
        let connection = self.connect().await?;
        connection.ensure(folder, epoch).await?;
        let piece = connection.section(uid, Some(section), start, PIECE as u32);
        let Some((piece, _)) = piece.await? else {
            return Ok(None);
        };
        let last = piece.len() < PIECE;
        let (bytes, used, damaged) = part.decode(&piece, last);
        Ok(Some(Piece {
            bytes,
            next: (!last).then_some(from + used as u64),
            damaged,
        }))
    }

    async fn listen(
        &mut self,
        stop: Pin<&mut (impl Future<Output = ()> + Send)>,
    ) -> Result<Option<String>> {
        let ready = |connection: &&mut Connection| connection.idles && connection.seen.is_some();
        let Some(connection) = self.connection.as_mut().filter(ready) else {
            stop.await;
            return Ok(None);
        };
        let news = connection.listen(stop).await?;
        Ok(news.then(|| INBOX.to_owned()))
    }

    fn disconnect(&mut self) {
        self.connection = None;
    }
}
