//! IMAP over TLS with a password (ADR-0011). One scope per folder, with message IDs
//! `UIDVALIDITY/UID`. See ADR-0009 and trials D7–12.
use super::{
    Batch, CALL_LIMIT, Coverage, Failure, Item, Mailbox, Marks, Mutation, Position, Refusal,
    Written,
};
use crate::{
    outbox::since_1970,
    tls::{self, CONNECT_LIMIT},
};
use Failure::{AccessLost, Expired, Interrupted, LoginRefused, Protocol};
use aether_storage::Server;
use imap_next::{
    Interrupt, Io, State,
    client::{Client, Event, Options},
    imap_types::{
        auth::{AuthMechanism, AuthenticateData},
        command::{Command, CommandBody, FetchModifier, SelectParameter},
        core::{Atom, Vec1},
        extensions::enable::CapabilityEnable,
        fetch::{MacroOrMessageDataItemNames, MessageDataItem, MessageDataItemName},
        flag::{Flag, FlagFetch, FlagNameAttribute, FlagPerm, StoreResponse, StoreType},
        mailbox::Mailbox as Name,
        response::{Capability, Code, Data, GreetingKind, Status, StatusBody, StatusKind},
        sequence::{SeqOrUid, Sequence, SequenceSet},
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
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
/// How long flags may be out of date where only a comparison shows that they changed.
const COMPARE_EVERY: Duration = Duration::from_secs(600);
/// The same where the server says so itself, in case it leaves something out.
const COMPARE_ANYWAY: Duration = Duration::from_secs(24 * 60 * 60);
/// Longer subjects are cut, so that a full page stays under the page cap.
const SUBJECT: usize = 4096;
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
    /// Folders in which this account changed a flag that has not been read back yet.
    written: BTreeSet<String>,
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

/// What is left of an answer that did not fit in one page. It is only good for a request that
/// continues at `at`.
struct Ahead {
    at: Spot,
    /// The rest of a server report, or the deletions that a comparison found. It has no
    /// checkpoint inside, so `at` stays until it ends.
    report: IntoIter<(u32, Item)>,
    /// Messages that a comparison found and that are not stored.
    missing: Vec<u32>,
    /// Where `at` moves once both are returned.
    settled: Option<Spot>,
    /// UIDs from here on arrived after the folder was selected.
    end: u32,
    /// The tag of a running FETCH whose responses are still being read.
    fetch: Option<String>,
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
    /// The first message that was not compared yet, and the last UID that came in order.
    held: Option<(u32, BTreeSet<String>)>,
    last: u32,
    /// How many messages the server named, and how many are stored.
    named: u32,
    stored: u32,
    /// Stored but not named, so far.
    gone: BTreeSet<u32>,
    /// Named but not stored.
    missing: Vec<u32>,
    /// A flag changed while the list was read, so the next poll has to compare again.
    stale: bool,
}

struct Connection {
    socket: TlsStream<TcpStream>,
    client: Client,
    tags: u32,
    /// A command has not completed. After a dropped call the next one must not start.
    busy: bool,
    /// The server confirmed QRESYNC, so it reports changed flags and deletions.
    qresync: bool,
    /// It has CONDSTORE, so it reports changed flags, but no deletions.
    condstore: bool,
    selected: Option<Selected>,
    ahead: Option<Ahead>,
}

enum Reply {
    Data(Data<'static>),
    Code(Code<'static>),
    End(StatusBody<'static>),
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

fn names<'a>(flags: impl IntoIterator<Item = &'a Flag<'a>>) -> BTreeSet<String> {
    let name = |flag: &Flag<'_>| {
        if let Some((name, _)) = SYSTEM.iter().find(|(_, system)| system == flag) {
            return Some((*name).to_owned());
        }
        let name = flag.to_string().to_ascii_lowercase();
        // A keyword must not pass for a system flag.
        (!SYSTEM.iter().any(|(system, _)| *system == name)).then_some(name)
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
    subject: Option<String>,
}

impl Message {
    fn new(items: Vec1<MessageDataItem<'static>>) -> Self {
        let (mut uid, mut flags, mut subject) = (None, None, None);
        for item in items {
            match item {
                MessageDataItem::Uid(n) => uid = Some(n.get()),
                MessageDataItem::Flags(list) => {
                    flags = Some(names(list.iter().filter_map(|flag| match flag {
                        FlagFetch::Flag(flag) => Some(flag),
                        // Only says which session saw the message first.
                        FlagFetch::Recent => None,
                    })));
                }
                // shortcut: encoded words stay encoded. Decode them with the MIME parser that
                // is chosen for message bodies.
                MessageDataItem::Envelope(envelope) => {
                    let text = envelope.subject.into_option().unwrap_or_default();
                    let mut text = String::from_utf8_lossy(&text).into_owned();
                    text.truncate(text.floor_char_boundary(SUBJECT));
                    subject = Some(text);
                }
                _ => {}
            }
        }
        Self {
            uid,
            flags,
            subject,
        }
    }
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
fn fetch(first: u32, last: u32, subject: bool) -> Result<CommandBody<'static>> {
    let uids = SequenceSet::try_from(first..=last).map_err(|_| Protocol)?;
    Ok(fetch_set(uids, subject))
}

fn fetch_set(sequence_set: SequenceSet, subject: bool) -> CommandBody<'static> {
    let mut items = vec![MessageDataItemName::Uid, MessageDataItemName::Flags];
    if subject {
        items.push(MessageDataItemName::Envelope);
    }
    CommandBody::Fetch {
        sequence_set,
        macro_or_item_names: MacroOrMessageDataItemNames::MessageDataItemNames(items),
        uid: true,
        modifiers: Vec::new(),
    }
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
            qresync: false,
            condstore: false,
            selected: None,
            ahead: None,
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
        if offered.contains(&Capability::QResync) {
            let qresync = CapabilityEnable::try_from("QRESYNC").map_err(|_| Protocol)?;
            let capabilities = Vec1::from(qresync.clone());
            let mut enabled = false;
            this.run(CommandBody::Enable { capabilities }, |data| {
                if let Data::Enabled { capabilities } = data {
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
        self.run(CommandBody::Capability, |data| {
            if let Data::Capability(list) = data {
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
        let tag = self.send(body)?;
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

    async fn event(&mut self) -> Result<Event> {
        loop {
            match self.client.next() {
                Ok(event) => return Ok(event),
                Err(Interrupt::Io(Io::Output(bytes))) => {
                    let sent = self.socket.write_all(&bytes).await;
                    sent.map_err(|_| Interrupted)?;
                    // TLS can hold back what the socket did not take at once.
                    self.socket.flush().await.map_err(|_| Interrupted)?;
                }
                Err(Interrupt::Io(Io::NeedMoreInput)) => {
                    let mut bytes = [0; 4096];
                    let read = self.socket.read(&mut bytes).await;
                    match read.map_err(|_| Interrupted)? {
                        0 => return Err(Interrupted),
                        n => self.client.enqueue_input(&bytes[..n]),
                    }
                }
                Err(Interrupt::Error(_)) => return Err(Protocol),
            }
        }
    }

    /// Queues a command. Its bytes leave with the first `reply`.
    fn send(&mut self, body: CommandBody<'static>) -> Result<String> {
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
            match self.event().await? {
                Event::CommandSent { .. } => {}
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
                _ => return Err(Protocol),
            }
        }
    }

    /// Runs a command that only reads.
    async fn run(
        &mut self,
        body: CommandBody<'static>,
        mut each: impl FnMut(Data<'static>) -> Result<()>,
    ) -> Result<()> {
        let tag = self.send(body)?;
        loop {
            match self.reply(&tag).await? {
                Reply::Data(data) => each(data)?,
                Reply::Code(_) => {}
                Reply::End(end) => return done(&end),
            }
        }
    }

    /// Opens a folder. With `since`, returns what QRESYNC reports about the messages below
    /// `since.next`, and every deletion.
    async fn select(&mut self, folder: &str, since: Option<Spot>) -> Result<Vec<(u32, Item)>> {
        self.selected = None;
        self.ahead = None;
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
        let tag = self.send(CommandBody::Select {
            mailbox,
            parameters,
        })?;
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
                        FlagPerm::Flag(flag) => Some(flag),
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
                Reply::Data(Data::Fetch { items, .. }) => {
                    let Some(spot) = resync else { continue };
                    let message = Message::new(items);
                    let uid = message.uid.ok_or(Protocol)?;
                    let flags = message.flags.ok_or(Protocol)?;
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
        self.run(command, |data| {
            if let Data::Fetch { items, .. } = data
                && let message = Message::new(items)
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
                Reply::Data(Data::Fetch { items, .. }) => {
                    let message = Message::new(items);
                    match (message.uid, message.flags) {
                        // Newer than the position.
                        (Some(uid), _) if uid >= end => {}
                        (Some(uid), Some(flags)) if uid > listing.last => {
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
                    _ => Some(self.send(fetch(1, end - 1, false)?)?),
                },
                held: None,
                last: 0,
                named: 0,
                stored: 0,
                gone: BTreeSet::new(),
                missing: Vec::new(),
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
                    Some((named, _)) if named < uid => listing.missing.push(named),
                    Some((named, flags)) if named == uid => {
                        if flags != known.flags {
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
            let Some((named, _)) = listing.held.take() else {
                break;
            };
            listing.missing.push(named);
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
            // A message that never gets a text counts too, or every poll would compare again.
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
        let mut ahead = match self.ahead.take() {
            Some(ahead) if here && Some(ahead.at) == at => ahead,
            // The list it would continue is gone.
            _ if matches!(way, Way::Compare(_)) => return Err(Interrupted),
            _ => self.start(folder, at, &way).await?,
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
        // An empty page must not promise more.
        while changes.is_empty() && !ahead.missing.is_empty() {
            let rest = ahead.missing.split_off(limit.min(ahead.missing.len()));
            let wanted = std::mem::replace(&mut ahead.missing, rest);
            changes = self.texts(&wanted).await?;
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

        if ahead.fetch.is_none() && ahead.at.next < ahead.end {
            ahead.fetch = Some(self.send(fetch(ahead.at.next, ahead.end - 1, true)?)?);
        }
        while let Some(tag) = ahead.fetch.as_ref().filter(|_| changes.len() < limit) {
            match self.reply(tag).await? {
                Reply::Data(Data::Fetch { items, .. }) => {
                    let message = Message::new(items);
                    // Without a subject the server reports a change made just now. The next
                    // poll finds it, because `at` is older.
                    let Some(subject) = message.subject else {
                        continue;
                    };
                    let uid = message.uid.ok_or(Protocol)?;
                    let flags = message.flags.ok_or(Protocol)?;
                    // The position is the last UID, so nothing may come after it out of order.
                    if uid < ahead.at.next || uid >= ahead.end {
                        return Err(Protocol);
                    }
                    ahead.at.next = uid + 1;
                    if ahead.count_new {
                        ahead.at.count = ahead.at.count.saturating_add(1);
                    }
                    changes.push((uid, Item::Put(subject, marks(flags))));
                }
                Reply::End(end) => {
                    done(&end)?;
                    ahead.fetch = None;
                    ahead.at.next = ahead.end;
                }
                _ => {}
            }
        }
        let changes = named(changes);
        let more = ahead.fetch.is_some();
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

    /// Messages that were found but are not stored. One without a text is left out.
    async fn texts(&mut self, uids: &[u32]) -> Result<Vec<(u32, Item)>> {
        let set = SequenceSet::try_from(uids).map_err(|_| Protocol)?;
        let mut found = BTreeMap::new();
        self.run(fetch_set(set, true), |data| {
            if let Data::Fetch { items, .. } = data
                && let message = Message::new(items)
                && let Some(subject) = message.subject
            {
                let uid = message.uid.filter(|uid| uids.contains(uid));
                let flags = message.flags.ok_or(Protocol)?;
                found.insert(uid.ok_or(Protocol)?, Item::Put(subject, marks(flags)));
            }
            Ok(())
        })
        .await?;
        Ok(found.into_iter().collect())
    }

    /// Opens the folder at a position, or at its beginning.
    async fn start(&mut self, folder: &str, at: Option<Spot>, way: &Way<'_>) -> Result<Ahead> {
        let since = at.filter(|_| !matches!(way, Way::Scan));
        let mut report = self.select(folder, since).await?;
        let selected = self.selected.as_ref().ok_or(Interrupted)?;
        let (epoch, modseq, end) = (selected.epoch, selected.modseq, selected.next);
        // QRESYNC reports deletions. Otherwise the messages are counted.
        let count_new = !(self.qresync && modseq > 0);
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
        Ok(Ahead {
            at,
            report: report.into_iter(),
            missing: Vec::new(),
            // A scan's cursor dates from its start, and a comparison that stands in for the
            // report has to end first.
            settled: since.filter(|_| !blind).map(|_| Spot { modseq, ..at }),
            end,
            fetch: None,
            count_new,
            check_count,
            comparison: if due {
                Comparison::Due
            } else {
                Comparison::None
            },
        })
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
        let sent = self.send(CommandBody::Store {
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
        });
        let tag = match sent {
            Ok(tag) => tag,
            Err(failure) => return Written::NotSent(failure),
        };
        let mut shown = false;
        loop {
            match self.reply(&tag).await {
                Err(_) => return Written::Unknown,
                Ok(Reply::Data(Data::Fetch { items, .. })) => {
                    let message = Message::new(items);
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
            written: BTreeSet::new(),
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
        let mut folders = BTreeSet::new();
        let each = |data| {
            let Data::List { items, mailbox, .. } = data else {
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
                let name = match mailbox {
                    Name::Inbox => "INBOX".to_owned(),
                    Name::Other(name) => {
                        String::from_utf8(name.as_ref().to_vec()).map_err(|_| Protocol)?
                    }
                };
                folders.insert(name);
            }
            (folders.len() <= HELD).then_some(()).ok_or(Protocol)
        };
        // Every round starts here. A connection that died while the computer slept gives no
        // other sign than silence.
        let kept = self.connection.is_some();
        let limit = if kept { CONNECT_LIMIT } else { CALL_LIMIT };
        let listed = timeout(limit, self.connect().await?.run(list, each)).await;
        listed.map_err(|_| Interrupted)??;
        Ok(folders.into_iter().collect())
    }

    async fn page(&mut self, folder: &str, from: Position<'_>, limit: usize) -> Result<Batch> {
        // Without a report from the server, only a comparison shows this account's own change.
        let every = match self.written.contains(folder) {
            true => Duration::ZERO,
            false => self.compare_every,
        };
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
        let batch = connection.page(folder, at, way, limit).await?;
        if matches!(batch.coverage, Coverage::Delta { more: false, .. }) {
            self.written.remove(folder);
        }
        Ok(batch)
    }

    async fn write(&mut self, folder: &str, change: &Mutation) -> Written {
        let Some(uid) = uid(&change.id) else {
            return Written::Refused(Refusal::Invalid);
        };
        let written = match self.connect().await {
            Ok(connection) => connection.store(folder, uid, change).await,
            Err(failure) => Written::NotSent(failure),
        };
        if matches!(written, Written::Done | Written::Unknown) {
            self.written.insert(folder.to_owned());
        }
        written
    }

    async fn observe(&mut self, folder: &str, id: &str) -> Result<Option<Marks>> {
        let [epoch, wanted] = uid(id).ok_or(Protocol)?;
        let connection = self.connect().await?;
        connection.ensure(folder, epoch).await?;
        let mut found = None;
        let each = |data| {
            if let Data::Fetch { items, .. } = data {
                let message = Message::new(items);
                if message.uid == Some(wanted) {
                    found = Some(marks(message.flags.ok_or(Protocol)?));
                }
            }
            Ok(())
        };
        connection.run(fetch(wanted, wanted, false)?, each).await?;
        Ok(found)
    }

    fn disconnect(&mut self) {
        self.connection = None;
    }
}
