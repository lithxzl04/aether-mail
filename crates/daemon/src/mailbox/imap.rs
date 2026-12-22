//! IMAP over TLS with a password (ADR-0011). One scope per folder, with message IDs
//! `UIDVALIDITY/UID`. See ADR-0009 and trials D7–12.
use super::{
    Batch, CALL_LIMIT, Coverage, Failure, Item, Mailbox, Marks, Mutation, Position, Refusal,
    Written,
};
use crate::tls::{self, CONNECT_LIMIT};
use Failure::{AccessLost, Expired, Interrupted, LoginRefused, Protocol};
use aether_storage::Server;
use imap_next::{
    Interrupt, Io, State,
    client::{Client, Event, Options},
    imap_types::{
        auth::{AuthMechanism, AuthenticateData},
        command::{Command, CommandBody, SelectParameter},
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
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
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
/// Bound on what is held in memory at once: folders, or changes in one QRESYNC report.
const HELD: usize = 10_000;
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

pub(super) struct Imap {
    tls: Arc<ClientConfig>,
    server: Server,
    /// Every new connection needs it.
    password: Zeroizing<String>,
    connection: Option<Connection>,
}

/// How far a folder has been read. This is both the scan token and the cursor: every UID below
/// `next` was returned, and changes to those after `modseq` were not.
#[derive(Clone, Copy, PartialEq)]
struct Spot {
    epoch: u32,
    /// Zero without QRESYNC.
    modseq: u64,
    next: u32,
    /// Without QRESYNC, the UIDs and flags below `next` as they were returned.
    digest: u64,
}

struct Selected {
    folder: String,
    epoch: u32,
    modseq: u64,
    next: u32,
    writable: bool,
    /// The flags that can be stored, and whether new keywords can be made.
    permanent: Option<(BTreeSet<String>, bool)>,
}

/// What is left of an answer that did not fit in one page. It is only good for a request that
/// continues at `at`.
struct Ahead {
    at: Spot,
    /// The rest of a QRESYNC report. It has no checkpoint inside, so `at` stays until it ends.
    report: IntoIter<(u32, Item)>,
    /// Where `at` moves once the report has ended.
    modseq: u64,
    /// UIDs from here on arrived after the folder was selected.
    end: u32,
    /// The tag of a running FETCH whose responses are still being read.
    fetch: Option<String>,
}

struct Connection {
    socket: TlsStream<TcpStream>,
    client: Client,
    tags: u32,
    /// A command has not completed. After a dropped call the next one must not start.
    busy: bool,
    qresync: bool,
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
            digest: parts.next()?.parse().ok()?,
        };
        (parts.next().is_none() && spot.epoch > 0 && spot.next > 0).then_some(spot)
    }

    fn token(&self) -> String {
        let Self {
            epoch,
            modseq,
            next,
            digest,
        } = self;
        format!("{epoch} {modseq} {next} {digest}")
    }
}

/// Another Rust release may hash differently. That costs one new scan.
fn chain(digest: u64, uid: u32, flags: &BTreeSet<String>) -> u64 {
    let mut hasher = DefaultHasher::new();
    (digest, uid, flags).hash(&mut hasher);
    hasher.finish()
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
    let mut items = vec![MessageDataItemName::Uid, MessageDataItemName::Flags];
    if subject {
        items.push(MessageDataItemName::Envelope);
    }
    Ok(CommandBody::Fetch {
        sequence_set: SequenceSet::try_from(first..=last).map_err(|_| Protocol)?,
        macro_or_item_names: MacroOrMessageDataItemNames::MessageDataItemNames(items),
        uid: true,
        modifiers: Vec::new(),
    })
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
        if this.capabilities().await?.contains(&Capability::QResync) {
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
            this.qresync = enabled;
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
                Event::DataReceived { data } => return Ok(Reply::Data(data)),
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
        }
        let mailbox = Name::try_from(folder.to_owned()).map_err(|_| AccessLost)?;
        let tag = self.send(CommandBody::Select {
            mailbox,
            parameters,
        })?;
        let (mut epoch, mut next, mut modseq, mut permanent) = (None, None, 0, None);
        let mut report = BTreeMap::new();
        let end = loop {
            match self.reply(&tag).await? {
                Reply::Code(Code::UidValidity(n)) => epoch = Some(n.get()),
                Reply::Code(Code::UidNext(n)) => next = Some(n.get()),
                Reply::Code(Code::HighestModSeq(n)) if self.qresync => modseq = n.get(),
                Reply::Code(Code::PermanentFlags(list)) => {
                    let any = list.contains(&FlagPerm::Asterisk);
                    let known = names(list.iter().filter_map(|flag| match flag {
                        FlagPerm::Flag(flag) => Some(flag),
                        FlagPerm::Asterisk => None,
                    }));
                    permanent = Some((known, any));
                }
                Reply::Code(_) => {}
                Reply::Data(Data::Vanished { known_uids, .. }) if resync.is_some() => {
                    for range in known_uids.0 {
                        let (a, b) = match range {
                            Sequence::Single(SeqOrUid::Value(n)) => (n.get(), n.get()),
                            Sequence::Range(SeqOrUid::Value(a), SeqOrUid::Value(b)) => {
                                (a.min(b).get(), a.max(b).get())
                            }
                            _ => return Err(Protocol),
                        };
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
            writable: end.code != Some(Code::ReadOnly),
            permanent,
        });
        Ok(report.into_iter().collect())
    }

    /// Whether the messages below `spot.next` are still the ones that were returned, with the
    /// same flags. An EXPUNGE only gives a position, so it is ignored here. The comparison
    /// notices what is missing, now or at the next poll (D11).
    // shortcut: one change to an old message costs a full scan, and each poll reads all flags.
    // Compare with the stored UIDs before large mailboxes without QRESYNC.
    async fn unchanged(&mut self, spot: Spot) -> Result<bool> {
        if spot.next == 1 {
            return Ok(true);
        }
        let (mut digest, mut last, mut same) = (0, 0, true);
        self.run(fetch(1, spot.next - 1, false)?, |data| {
            let Data::Fetch { items, .. } = data else {
                return Ok(());
            };
            let message = Message::new(items);
            match (message.uid, message.flags) {
                (Some(uid), Some(flags)) if uid > last && uid < spot.next => {
                    last = uid;
                    digest = chain(digest, uid, &flags);
                }
                (Some(uid), _) if uid >= spot.next => {}
                // Out of order, so the server reports a change made just now.
                _ => same = false,
            }
            Ok(())
        })
        .await?;
        Ok(same && digest == spot.digest)
    }

    async fn page(
        &mut self,
        folder: &str,
        at: Option<Spot>,
        scan: bool,
        limit: usize,
    ) -> Result<Batch> {
        let here = self.selected.as_ref().is_some_and(|s| s.folder == folder);
        let mut ahead = match self.ahead.take() {
            Some(ahead) if here && Some(ahead.at) == at => ahead,
            _ => self.start(folder, at, scan).await?,
        };
        let id = |uid| format!("{}/{uid}", ahead.at.epoch);

        let mut changes: Vec<_> = ahead.report.by_ref().take(limit).collect();
        if !changes.is_empty() {
            let split = ahead.report.len() > 0;
            if !split {
                ahead.at.modseq = ahead.modseq;
            }
            let changes = changes.into_iter().map(|(uid, item)| (id(uid), item));
            let changes = changes.collect();
            let more = split || ahead.at.next < ahead.end;
            let cursor = ahead.at.token();
            self.ahead = more.then_some(ahead);
            let coverage = Coverage::Delta { cursor, more };
            return Ok(Batch { coverage, changes });
        }
        ahead.at.modseq = ahead.modseq;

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
                    if ahead.at.modseq == 0 {
                        ahead.at.digest = chain(ahead.at.digest, uid, &flags);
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
        let changes = changes.into_iter().map(|(uid, item)| (id(uid), item));
        let changes = changes.collect();
        let more = ahead.fetch.is_some();
        let cursor = ahead.at.token();
        let coverage = match (scan, more) {
            (true, true) => Coverage::Part(cursor),
            (true, false) => Coverage::Full(cursor),
            (false, _) => Coverage::Delta { cursor, more },
        };
        self.ahead = more.then_some(ahead);
        Ok(Batch { coverage, changes })
    }

    /// Opens the folder at a position, or at its beginning.
    async fn start(&mut self, folder: &str, at: Option<Spot>, scan: bool) -> Result<Ahead> {
        let report = self.select(folder, at.filter(|_| !scan)).await?;
        let selected = self.selected.as_ref().ok_or(Interrupted)?;
        let (epoch, modseq, end) = (selected.epoch, selected.modseq, selected.next);
        let at = at.unwrap_or(Spot {
            epoch,
            modseq,
            next: 1,
            digest: 0,
        });
        // A position from before QRESYNC came or went has nothing to compare with.
        let known = at.epoch == epoch && at.next <= end && at.modseq <= modseq;
        if !known || (at.modseq == 0) != (modseq == 0) {
            return Err(Expired);
        }
        if !scan && modseq == 0 && !self.unchanged(at).await? {
            return Err(Expired);
        }
        Ok(Ahead {
            at,
            report: report.into_iter(),
            // A scan's cursor dates from its start.
            modseq: if scan { at.modseq } else { modseq },
            end,
            fetch: None,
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
    pub(super) fn new(tls: Arc<ClientConfig>, server: Server, password: Zeroizing<String>) -> Self {
        Self {
            tls,
            server,
            password,
            connection: None,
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
        let (at, scan) = match from {
            Position::Start => (None, true),
            Position::Resume(token) => (Some(Spot::parse(token).ok_or(Expired)?), true),
            Position::Since(cursor) => (Some(Spot::parse(cursor).ok_or(Expired)?), false),
        };
        if limit == 0 {
            return Err(Protocol);
        }
        self.connect().await?.page(folder, at, scan, limit).await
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
