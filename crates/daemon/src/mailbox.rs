//! Keeps one account's folders in step with a server: one task per account on the network
//! thread. An adapter speaks the protocol and never touches the store. This side decides when
//! to call it, what to commit and what an unknown outcome means.
//! See ADR-0009, ADR-0010 and .agents/design/provider-interface.md.
use crate::{
    hold,
    outbox::{self, Outbox, Step, Transport, since_1970},
    session::Event,
    writing::Letterhead,
};
use aether_core::Scope;
use aether_storage::{
    Attachment, Change, Envelope, Error, Filed, Goal, Marks, OperationState, Page, Place, Refusal,
    Store, Wish,
};
pub use aether_storage::{Move, Mutation};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    future::Future,
    io::Write,
    os::unix::net::UnixStream,
    pin::{Pin, pin},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    task::Poll,
    time::Duration,
};
use tokio::{
    sync::{Notify, mpsc, oneshot},
    task::spawn_blocking,
    time::{Instant, sleep, timeout, timeout_at},
};

pub mod imap;
pub mod jmap;
pub mod text;

/// Time between looks at an account that is up to date.
const POLL: Duration = Duration::from_secs(30);
/// After a change was queued, time for more of them and for taking it back.
const SETTLE: Duration = Duration::from_secs(1);
/// How often a hint of the server may start a look between two looks at everything, so one that
/// reports without end costs little (ADR-0027).
const HINTS: u32 = if cfg!(test) { 3 } else { 10 };
/// How long a move waits before it is sent, so that it can be taken back (ADR-0020).
pub const HOLD: Duration = Duration::from_secs(10);
/// Bound on one adapter call, so a server that stops answering cannot hold an account forever.
const CALL_LIMIT: Duration = Duration::from_secs(300);
/// How long a server may send nothing while it owes an answer. A network that went away during a
/// call gives no other sign. Longer than a busy server needs, because one that always took longer
/// would be asked the same again without end.
const ANSWER_LIMIT: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 60 });
/// Page cap (ADR-0005), so that a lock never waits for a long commit.
const PAGE: usize = if cfg!(test) { 3 } else { 125 };
const PAGE_BYTES: usize = 1 << 20;
/// Messages whose text is fetched at once, and how much of each.
const TEXTS: usize = 8;
const TEXT_BYTES: u32 = 256 << 10;
/// The same for a message that the user opened. A little less than the longest answer of the IMAP
/// adapter.
const OPENED_BYTES: u32 = 1000 << 10;
/// Most that is fetched of a file at once. Base64 makes it a third longer in a JMAP answer.
const PIECE: usize = OPENED_BYTES as usize;
/// How many opened messages can wait for their text.
const OPENED: usize = 8;
/// How often the server may fail at a message before it has to wait for the next unlock. More than
/// a bad connection does by chance. After this many such messages the whole folder waits.
const TRIES: u32 = 4;
const BAD: usize = 20;
/// Longest sender and subject, each. They come on top of the page cap, because most of a page can
/// be the texts that they were taken from.
const LABEL: usize = 1024;
/// Bounds on a server's pause (ADR-0011), so that every pause ends: for one whose length cannot be
/// read, and for one far too long.
const UNREADABLE_PAUSE: Duration = Duration::from_secs(15 * 60);
const LONGEST_PAUSE: Duration = Duration::from_secs(24 * 60 * 60);
/// Stored messages handed to an adapter at once for a comparison.
const WINDOW: usize = if cfg!(test) { 4 } else { 1000 };
/// Reads spent on a change with an unknown outcome before it is given up (D21, ADR-0019).
const CHECKS: u32 = 3;

/// What some folders are called where the server does not mark them, in lower case, by the role
/// that they get.
const NAMES: [(&str, &[&str]); 3] = [
    ("archive", &["archive", "archives"]),
    ("trash", &["trash"]),
    (SENT, &["sent", "sent items", "sent mail", "sent messages"]),
];
/// The role of the folder for sent mail.
const SENT: &str = "sent";
/// The archive that Aether creates. It has to be one of the names above.
const ARCHIVE: &str = "Archive";

/// Gives a mailbox the role that its name stands for, if the server marks none for it. The names
/// are those at the top level. If several fit, all of them get it, so that nobody picks one.
fn recognize(found: Vec<(Option<String>, Place)>) -> Vec<Place> {
    let marked = |role: &str| {
        let has = |(_, place): &(_, Place)| place.role.as_deref() == Some(role);
        found.iter().any(has)
    };
    let open = NAMES.iter().filter(|(role, _)| !marked(role));
    let open: Vec<_> = open.collect();
    let places = found.into_iter().map(|(name, mut place)| {
        if let (Some(name), None) = (name, &place.role) {
            let name = name.to_ascii_lowercase();
            let fits = open.iter().find(|(_, names)| names.contains(&&*name));
            place.role = fits.map(|(role, _)| (*role).to_owned());
        }
        place
    });
    places.collect()
}

/// The one mailbox for a move, or `None` if there is no archive yet. The user has to be told if
/// it is not clear.
fn target(places: &[Place], to: Goal) -> Result<Option<&Place>, Written> {
    let mut fit = places
        .iter()
        .filter(|p| p.role.as_deref() == Some(to.role()));
    match (fit.next(), fit.next(), to) {
        (Some(place), None, _) => Ok(Some(place)),
        (None, _, Goal::Archive) => Ok(None),
        _ => Err(Written::Refused(Refusal::Unsupported)),
    }
}

/// Where the committed state of a folder says to continue.
#[derive(Clone, Copy)]
pub enum Position<'a> {
    Start,
    Resume(&'a str),
    Since(&'a str),
    /// The next stored messages of a comparison, by the bytes of their IDs. Empty after the last.
    Compare {
        cursor: &'a str,
        stored: &'a [(String, Marks)],
    },
}

/// What a page covers. The strings mean nothing outside the adapter.
pub enum Coverage {
    /// Part of a full scan, continuing at the token.
    Part(String),
    /// The end of a full scan. The cursor dates from the start of the scan, so the next delta
    /// reports whatever changed meanwhile.
    Full(String),
    /// Replaying from `cursor` must report everything not yet returned. Without `more` the
    /// folder is current as of when the server made the report, not as of now.
    Delta { cursor: String, more: bool },
    /// A delta that only a comparison can complete. It continues with the messages stored after
    /// this ID, which has to grow.
    Compare { cursor: String, after: String },
}

pub enum Item {
    /// The adapter shortens the sender and the subject with [`label`].
    Put(String, Envelope, Marks),
    /// Only in a delta, for a message that existed at the cursor.
    Mark(Marks),
    Gone,
}

fn label(text: &str) -> String {
    text[..text.floor_char_boundary(LABEL)].to_owned()
}

/// The names and addresses of a From header, as `Name <address>`.
fn sender<'a>(from: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let from = from.map(|(name, address)| match name.trim() {
        "" => address.to_owned(),
        name => format!("{name} <{address}>"),
    });
    label(&from.collect::<Vec<_>>().join(", "))
}

/// Changes by message ID. An ID carries the protocol epoch, such as `UIDVALIDITY/UID`.
pub struct Batch {
    pub coverage: Coverage,
    pub changes: Vec<(String, Item)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The connection failed, or the server is briefly unavailable without naming a delay.
    Interrupted,
    /// The server's certificate is not valid for it, so nothing was sent. A network that asks
    /// for a login first can cause it too.
    Untrusted,
    /// The server asked for quiet. `None` if its delay cannot be read.
    Paused(Option<Duration>),
    /// The position means nothing to the server any more. Only a new scan helps.
    Expired,
    LoginRefused,
    /// The folder is no longer there for this login.
    AccessLost,
    /// The server broke the protocol, or the adapter broke this contract.
    Protocol,
}

/// What is known about a change that was asked for. There is no plain error, because it would
/// not say whether the change may have happened.
#[cfg_attr(test, derive(Debug, PartialEq))]
pub enum Written {
    /// The server confirmed this exact change.
    Done,
    /// Nothing left this process, or the server certainly did not look at it.
    NotSent(Failure),
    Refused(Refusal),
    /// Anything else.
    Unknown,
}

/// What a server gave of a message.
#[derive(Debug, PartialEq)]
pub enum Body {
    /// As it was sent, and whether there is more of it.
    Raw(Vec<u8>, bool),
    /// Taken apart by the server.
    Parts(Parts),
}

#[derive(Debug, Default, PartialEq)]
pub struct Parts {
    /// Each with whether it is HTML.
    pub text: Vec<(String, bool)>,
    pub html: Vec<String>,
    pub attachments: Vec<Attachment>,
    pub cut: bool,
    pub head: Box<Letterhead>,
}

/// A file inside a message.
#[derive(Debug, PartialEq)]
pub struct File {
    pub attachment: Attachment,
    pub cid: Option<String>,
    /// How to find it again. It means nothing outside the adapter.
    pub part: String,
    /// More bytes than this it cannot have.
    pub most: u64,
}

/// A piece of a file, of at most [`PIECE`] bytes.
#[derive(Debug, PartialEq)]
pub struct Piece {
    pub bytes: Vec<u8>,
    /// Where the next one starts, or `None` after the last. It means nothing outside the adapter.
    pub next: Option<u64>,
    /// Some of it could not be decoded.
    pub damaged: bool,
}

/// One login at one server. Futures are dropped at an await point when the session locks, and
/// must never block the runtime thread. An adapter does not retry on its own.
pub trait Mailbox: Send + 'static {
    /// The account's folders, each by whatever the adapter needs to find it again.
    fn folders(&mut self) -> impl Future<Output = Result<Vec<String>, Failure>> + Send;
    /// The mailboxes inside a folder that was just listed. By default it is the only one.
    fn mailboxes(
        &mut self,
        folder: &str,
    ) -> impl Future<Output = Result<Vec<Place>, Failure>> + Send {
        let own = Place {
            remote: String::new(),
            name: folder.to_owned(),
            role: (folder == "INBOX").then(|| "inbox".to_owned()),
        };
        async { Ok(vec![own]) }
    }
    /// At most `limit` changes. The caller commits them before it asks for more.
    fn page(
        &mut self,
        folder: &str,
        from: Position<'_>,
        limit: usize,
    ) -> impl Future<Output = Result<Batch, Failure>> + Send;
    fn write(&mut self, folder: &str, change: &Mutation) -> impl Future<Output = Written> + Send;
    /// Moves a message, and creates the archive if there is none. Never `Done` without a sign that
    /// it happened.
    fn relocate(&mut self, _folder: &str, _wish: &Move) -> impl Future<Output = Written> + Send {
        async { Written::Refused(Refusal::Unsupported) }
    }
    /// Whether a move that may have been sent has happened. By default it has if the message is
    /// not in its folder any more.
    fn relocated(
        &mut self,
        folder: &str,
        wish: &Move,
    ) -> impl Future<Output = Result<bool, Failure>> + Send {
        async { Ok(self.observe(folder, &wish.id).await?.is_none()) }
    }
    /// The current marks of one message, or `None` if it does not exist.
    fn observe(
        &mut self,
        folder: &str,
        id: &str,
    ) -> impl Future<Output = Result<Option<Marks>, Failure>> + Send;
    /// The first `limit` bytes or so of some messages, by ID. One that is left out is gone, or the
    /// server has nothing of it.
    fn bodies(
        &mut self,
        _folder: &str,
        _ids: &[String],
        _limit: u32,
    ) -> impl Future<Output = Result<Vec<(String, Body)>, Failure>> + Send {
        async { Ok(Vec::new()) }
    }
    /// All files inside a message, or `None` if it is gone.
    fn files(
        &mut self,
        _folder: &str,
        _id: &str,
    ) -> impl Future<Output = Result<Option<Vec<File>>, Failure>> + Send {
        async { Ok(None) }
    }
    /// A piece of one of them, from the beginning with 0. Only the caller remembers how far it is,
    /// so it can go on after a broken connection. `None` if the message or the file is gone.
    fn piece(
        &mut self,
        _folder: &str,
        _id: &str,
        _part: &str,
        _from: u64,
    ) -> impl Future<Output = Result<Option<Piece>, Failure>> + Send {
        async { Ok(None) }
    }
    /// Keeps a message that the user has sent in the folder for those, marked as read. With `again`
    /// an earlier try may have done it already. False if the server has no such folder, or several,
    /// or does not take the message. By default the server does it on its own.
    fn keep(
        &mut self,
        _message: &[u8],
        _again: bool,
    ) -> impl Future<Output = Result<bool, Failure>> + Send {
        async { Ok(false) }
    }
    /// Waits until the server says that a folder changed, and names it. `None` once `stop` ends.
    /// Only a hint: the caller looks for itself, and one that got lost shows at the next look. It
    /// has no time limit from outside, so an adapter bounds every step but the waiting. By default
    /// the server says nothing (ADR-0027).
    fn listen(
        &mut self,
        stop: Pin<&mut (impl Future<Output = ()> + Send)>,
    ) -> impl Future<Output = Result<Option<String>, Failure>> + Send {
        async {
            stop.await;
            Ok(None)
        }
    }
    /// Forgets the connection and anything read ahead on it, which may belong to a position
    /// that no longer applies. The next call connects again.
    fn disconnect(&mut self);
}

/// Work for the storage thread.
pub type Job = Box<dyn FnOnce(&mut Store) + Send>;

/// Why an account's round ended early.
#[derive(Debug, PartialEq)]
enum Stop {
    Locked,
    Storage,
    Server(Failure),
}

impl From<Failure> for Stop {
    fn from(failure: Failure) -> Self {
        Self::Server(failure)
    }
}

/// The network side's way to the store.
/// The state of an account from the server's first answer until everything is here.
pub const FETCHING: &str = "fetching";

struct Db {
    account: u64,
    events: mpsc::Sender<Event>,
}

impl Db {
    /// Runs one step on the storage thread. Once this returns, the step is durable.
    async fn ask<T: Send + 'static>(
        &self,
        step: impl FnOnce(&mut Store) -> aether_storage::Result<T> + Send + 'static,
    ) -> Result<T, Stop> {
        self.send(Event::Store, step).await
    }

    async fn send<T: Send + 'static>(
        &self,
        event: impl FnOnce(Job) -> Event,
        step: impl FnOnce(&mut Store) -> aether_storage::Result<T> + Send + 'static,
    ) -> Result<T, Stop> {
        let (answer, answered) = oneshot::channel();
        let job: Job = Box::new(move |store| {
            let _ = answer.send(step(store));
        });
        // A locked session drops the job unanswered.
        let _ = self.events.send(event(job)).await;
        let result = answered.await.map_err(|_| Stop::Locked)?;
        result.map_err(|_| Stop::Storage)
    }

    async fn show(&self, state: impl Into<String>) {
        let event = Event::State(self.account, state.into());
        let _ = self.events.send(event).await;
    }
}

async fn call<T>(answer: impl Future<Output = Result<T, Failure>>) -> Result<T, Failure> {
    let limited = timeout(CALL_LIMIT, answer).await;
    limited.unwrap_or(Err(Failure::Interrupted))
}

/// The result of `work`, or `None` if `stop` ended first. Then `work` is dropped, so it must be
/// something that loses nothing by that.
async fn unless<T>(
    mut stop: Pin<&mut impl Future<Output = ()>>,
    work: impl Future<Output = T>,
) -> Option<T> {
    let mut work = pin!(work);
    let first = std::future::poll_fn(|context| match work.as_mut().poll(context) {
        Poll::Ready(done) => Poll::Ready(Some(done)),
        Poll::Pending => stop.as_mut().poll(context).map(|()| None),
    });
    first.await
}

/// Doubles from a second to a minute, with jitter in the upper half.
fn backoff(failures: u32, random: u64) -> Duration {
    let ceiling = (1000_u64 << failures.saturating_sub(1).min(6)).min(60_000);
    Duration::from_millis(ceiling / 2 + random % (ceiling / 2 + 1))
}

fn random() -> u64 {
    getrandom::u64().unwrap_or(0)
}

/// What the user's programs want from an account's task.
#[derive(Default)]
pub struct Wishes {
    wake: Notify,
    /// For the task that sends over SMTP: there is a new message in the outbox.
    pub mail: Notify,
    /// A change waits to be sent.
    changed: AtomicBool,
    /// Messages that were opened before all of their text was there, the last one at the end.
    opened: Mutex<Vec<(Scope, String)>>,
    /// Questions about files, the first one at the start. Each client has at most one.
    wanted: Mutex<VecDeque<Want>>,
}

/// A question about the files of a message.
pub struct Want {
    pub scope: Scope,
    pub id: String,
    /// The file, and where to go on in it. `None` asks for the list.
    pub piece: Option<(String, u64)>,
    /// Closed once nobody waits any more.
    pub answer: oneshot::Sender<Given>,
    /// The account's task works on it.
    pub taken: Arc<AtomicBool>,
    /// Dropped last, so whoever waits then finds the answer, or that there will be none.
    pub bell: Bell,
}

pub type Given = Result<Option<Found>, Failure>;

#[derive(Debug, PartialEq)]
pub enum Found {
    Files(Vec<File>),
    Piece(Piece),
}

/// Wakes a client's thread when it is dropped.
pub struct Bell(pub UnixStream);

impl Drop for Bell {
    fn drop(&mut self) {
        // If it is full, the thread will wake up anyway.
        let _ = self.0.write(&[0]);
    }
}

impl Wishes {
    pub fn change(&self) {
        self.changed.store(true, Ordering::SeqCst);
        self.wake.notify_one();
    }

    /// A message was put into the outbox. Its account has one of two tasks for that.
    pub fn send(&self) {
        self.mail.notify_one();
        self.change();
    }

    /// Whether a change was queued since the last call.
    pub fn take_change(&self) -> bool {
        self.changed.swap(false, Ordering::SeqCst)
    }

    pub fn open(&self, scope: Scope, id: String) {
        let mut opened = hold(&self.opened);
        let new = (scope, id);
        opened.retain(|other| *other != new);
        // Nobody waits for the ones before that any more.
        if opened.len() >= OPENED {
            opened.remove(0);
        }
        opened.push(new);
        drop(opened);
        self.wake.notify_one();
    }

    /// The message that was opened last.
    pub fn take_opened(&self) -> Option<(Scope, String)> {
        hold(&self.opened).pop()
    }

    pub fn want(&self, want: Want) {
        let mut wanted = hold(&self.wanted);
        wanted.retain(|other| !other.answer.is_closed());
        wanted.push_back(want);
        drop(wanted);
        self.wake.notify_one();
    }

    pub fn take_wanted(&self) -> Option<Want> {
        let mut wanted = hold(&self.wanted);
        wanted.retain(|want| !want.answer.is_closed());
        let want = wanted.pop_front()?;
        want.taken.store(true, Ordering::SeqCst);
        Some(want)
    }
}

/// Runs until the session locks or the server refuses the login.
pub async fn sync<M: Mailbox, T: Transport>(
    account: u64,
    mut mailbox: M,
    events: mpsc::Sender<Event>,
    wishes: Arc<Wishes>,
    mut submission: Option<(T, Outbox)>,
) {
    let db = Db { account, events };
    match db
        .ask(move |store| store.pause(account, since_1970()))
        .await
    {
        Ok(Some(pause)) => wait_out(&db, pause).await,
        Ok(None) => {}
        Err(Stop::Locked) => return,
        // Without knowing whether the server asked for quiet, do not call it.
        Err(_) => return db.show("storage-error").await,
    }
    let mut failures = 0u32;
    // When to look at every folder. Until then, only at those where a change waits.
    let mut due = Instant::now();
    let mut texts = Texts::default();
    // The folder that the server gave a hint about, and how many hints there were since the last
    // look at every folder.
    let mut news: Option<String> = None;
    let mut hints = 0;
    loop {
        // Share the login serially. A pause on either path precedes the next claim.
        let step = match &mut submission {
            Some((transport, outbox)) => outbox::send_one(account, transport, outbox).await,
            None => Step::Idle(None),
        };
        let result = match step {
            Step::Locked => return,
            Step::Failed(error) => {
                mailbox.disconnect();
                Err(Stop::Server(error))
            }
            Step::Attempted(_) => {
                due = Instant::now();
                round(&db, &mut mailbox, true, None).await
            }
            Step::Idle(_) => {
                let all = Instant::now() >= due;
                round(&db, &mut mailbox, all, news.as_deref()).await
            }
        };
        news = None;
        // The round has shown that the server answers, so this try is not wasted.
        let result = match result {
            Ok(round) => copy(&db, &mut mailbox).await.map(|copied| (round, copied)),
            Err(stop) => Err(stop),
        };
        let stop = match result {
            Ok((round, copied)) => {
                let Round {
                    state,
                    held,
                    moved,
                    folders,
                } = round;
                failures = 0;
                if let Some(state) = state {
                    texts.folders = folders;
                    due = Instant::now() + POLL;
                    hints = 0;
                    db.show(state).await;
                } else {
                    // What is new there gets its text now.
                    for folder in folders {
                        texts.folders.retain(|other| *other != folder);
                        texts.folders.push_front(folder);
                    }
                }
                // The message is in another folder now, which should show it soon.
                if moved || copied {
                    due = Instant::now();
                }
                let Step::Idle(leaves) = step else {
                    continue;
                };
                let waits = held.into_iter().chain(leaves).min();
                let next = waits.map_or(due, |left| due.min(Instant::now() + left));
                let listens = hints < HINTS;
                match rest(&db, &mut mailbox, &mut texts, &wishes, next, listens).await {
                    Ok(hint) => {
                        hints += u32::from(hint.is_some());
                        news = hint;
                        continue;
                    }
                    Err(stop) => stop,
                }
            }
            Err(stop) => stop,
        };
        due = Instant::now();
        failures = failures.saturating_add(1);
        let retry = backoff(failures, random());
        let state = match stop {
            Stop::Locked => return,
            Stop::Storage => "storage-error".into(),
            Stop::Server(Failure::Paused(wait)) => {
                let pause = wait.unwrap_or(UNREADABLE_PAUSE).clamp(retry, LONGEST_PAUSE);
                // If this cannot be saved, the pause still holds until the next unlock.
                let _ = db
                    .ask(move |store| store.set_pause(account, Some(pause), since_1970()))
                    .await;
                wait_out(&db, pause).await;
                continue;
            }
            Stop::Server(Failure::LoginRefused) => return db.show("login-refused").await,
            Stop::Server(Failure::Interrupted) => format!("backoff-{failures}"),
            Stop::Server(Failure::Untrusted) => outbox::UNTRUSTED.into(),
            Stop::Server(Failure::Expired | Failure::AccessLost | Failure::Protocol) => {
                format!("protocol-error-{failures}")
            }
        };
        db.show(state).await;
        sleep(retry).await;
    }
}

/// What is left to fetch once the lists are up to date.
#[derive(Default)]
struct Texts {
    /// The folders that may have messages without a text.
    folders: VecDeque<(String, Scope)>,
    /// How often the server failed at a message, by the scope's number and its ID.
    failed: BTreeMap<(u64, String), u32>,
    /// The messages of which as much as possible was fetched, because the user opened them.
    opened: BTreeSet<(u64, String)>,
}

/// Fetches texts until the next round, which a change of the user starts early. So does a hint of
/// the server, if the task `listens`. Then this is the folder it is about.
async fn rest<M: Mailbox>(
    db: &Db,
    mailbox: &mut M,
    texts: &mut Texts,
    wishes: &Wishes,
    next: Instant,
    mut listens: bool,
) -> Result<Option<String>, Stop> {
    loop {
        let idle = texts.folders.is_empty()
            && hold(&wishes.opened).is_empty()
            && hold(&wishes.wanted).is_empty();
        let until = if idle { next } else { Instant::now() };
        let mut woken = false;
        let hint = {
            let wait = async { woken = timeout_at(until, wishes.wake.notified()).await.is_ok() };
            let mut wait = pin!(wait);
            if idle && listens {
                match mailbox.listen(wait.as_mut()).await {
                    Ok(hint) => hint,
                    Err(failure) => {
                        mailbox.disconnect();
                        if let Failure::Paused(_) = failure {
                            return Err(failure.into());
                        }
                        // Whatever is wrong, the next round finds it out. Trying again before
                        // that could mean a login every second.
                        listens = false;
                        None
                    }
                }
            } else {
                wait.await;
                None
            }
        };
        if wishes.take_change() || hint.is_some() {
            sleep(SETTLE).await;
            return Ok(hint);
        }
        if Instant::now() >= next {
            return Ok(None);
        }
        // One piece of a file at a time, so a long one holds nothing up.
        let done = if let Some((scope, id)) = wishes.take_opened() {
            open(db, mailbox, texts, wishes, scope, id).await
        } else if let Some(want) = wishes.take_wanted() {
            give(db, mailbox, want).await
        } else if woken {
            Ok(())
        } else {
            fetch(db, mailbox, texts).await
        };
        match done {
            // Those that failed together are tried alone. The next round finds out what became of
            // a folder.
            Err(Stop::Server(Failure::Protocol | Failure::Expired | Failure::AccessLost)) => {}
            done => done?,
        }
    }
}

/// Fetches more of a message that the user opened, and tells the window. The user can ask again
/// for one that the server failed at.
async fn open<M: Mailbox>(
    db: &Db,
    mailbox: &mut M,
    texts: &mut Texts,
    wishes: &Wishes,
    scope: Scope,
    id: String,
) -> Result<(), Stop> {
    let key = (scope.id, id.clone());
    let name = id.clone();
    // This also tells about a text that arrived since the window asked.
    let folder = db.ask(move |store| store.lacking(scope, &name)).await?;
    let Some(folder) = folder.filter(|_| !texts.opened.contains(&key)) else {
        return Ok(());
    };
    let done = get(db, mailbox, texts, &folder, scope, vec![id.clone()], true).await;
    match &done {
        Ok(()) => drop(texts.opened.insert(key)),
        Err(Stop::Server(Failure::Expired | Failure::AccessLost)) => {}
        Err(_) if texts.failed.get(&key) >= Some(&TRIES) => {}
        Err(_) => wishes.open(scope, id),
    }
    done
}

/// Answers a question about files. Whoever asked decides if it is asked again.
async fn give<M: Mailbox>(db: &Db, mailbox: &mut M, want: Want) -> Result<(), Stop> {
    let account = db.account;
    let bound = db.ask(move |store| store.bound(account)).await?;
    let folder = bound.into_iter().find(|(scope, _)| *scope == want.scope);
    let given = match (folder, &want.piece) {
        (None, _) => Ok(None),
        (Some((_, folder)), None) => {
            let files = call(mailbox.files(&folder, &want.id)).await;
            files.map(|files| files.map(Found::Files))
        }
        (Some((_, folder)), Some((part, from))) => {
            let piece = call(mailbox.piece(&folder, &want.id, part, *from)).await;
            piece.map(|piece| piece.map(Found::Piece))
        }
    };
    let failure = given.as_ref().err().copied();
    let _ = want.answer.send(given);
    drop(want.bell);
    match failure {
        None => Ok(()),
        Some(failure) => {
            mailbox.disconnect();
            Err(failure.into())
        }
    }
}

/// Fetches the newest texts of the first folder. The folder is done once it lacks none.
// shortcut: one folder after the other, so new mail in the last one gets its text late while the
// first ones are long. Compare the times of their newest messages if that shows.
async fn fetch<M: Mailbox>(db: &Db, mailbox: &mut M, texts: &mut Texts) -> Result<(), Stop> {
    let Some((folder, scope)) = texts.folders.front().cloned() else {
        return Ok(());
    };
    let failed = |id: &String| texts.failed.get(&(scope.id, id.clone())).copied();
    let bad = texts.failed.iter();
    let bad = bad.filter(|((folder, _), tries)| *folder == scope.id && **tries >= TRIES);
    let bad = bad.count();
    let limit = TEXTS + bad;
    let mut ids = db.ask(move |store| store.textless(scope, limit)).await?;
    ids.retain(|id| failed(id) < Some(TRIES));
    // One of those that failed together may be at fault, so each is tried alone.
    let sound = ids.iter().take_while(|id| failed(id).is_none()).count();
    ids.truncate(sound.clamp(1, TEXTS));
    if ids.is_empty() || bad >= BAD {
        texts.folders.pop_front();
        return Ok(());
    }
    get(db, mailbox, texts, &folder, scope, ids, false).await
}

/// Fetches and keeps the texts of these messages.
async fn get<M: Mailbox>(
    db: &Db,
    mailbox: &mut M,
    texts: &mut Texts,
    folder: &str,
    scope: Scope,
    ids: Vec<String>,
    opened: bool,
) -> Result<(), Stop> {
    let limit = if opened { OPENED_BYTES } else { TEXT_BYTES };
    let mut found: BTreeMap<_, _> = match call(mailbox.bodies(folder, &ids, limit)).await {
        Ok(found) => found.into_iter().collect(),
        Err(failure) => {
            mailbox.disconnect();
            match failure {
                Failure::Protocol | Failure::Interrupted => {
                    for id in ids {
                        *texts.failed.entry((scope.id, id)).or_default() += 1;
                    }
                }
                Failure::Expired | Failure::AccessLost => {
                    texts.folders.retain(|(_, other)| *other != scope);
                }
                _ => {}
            }
            return Err(failure.into());
        }
    };
    // On a thread of its own, because it can take a while.
    let read = spawn_blocking(move || -> Vec<_> {
        let read = |id: String| {
            let text = found.remove(&id).and_then(text::message);
            (id, text)
        };
        ids.into_iter().map(read).collect()
    });
    let read = read.await.map_err(|_| Stop::Locked)?;
    let keep = move |store: &mut Store| {
        for (id, text) in &read {
            store.keep_text(scope, id, text.as_ref(), since_1970(), opened)?;
        }
        Ok(())
    };
    // Only the opened message is on the screen.
    let event = if opened { Event::Store } else { Event::Quiet };
    db.send(event, keep).await
}

/// Files the copy of a message that was sent over SMTP. True if one was.
async fn copy<M: Mailbox>(db: &Db, mailbox: &mut M) -> Result<bool, Stop> {
    let account = db.account;
    let claimed = db.ask(move |store| store.claim_copy(account)).await?;
    let Some(filing) = claimed else {
        return Ok(false);
    };
    let kept = call(mailbox.keep(&filing.message, filing.tries > 1)).await;
    let filed = match kept {
        Ok(true) => Filed::Yes,
        Ok(false) => Filed::Never,
        Err(_) => Filed::NotYet,
    };
    if kept.is_err() {
        mailbox.disconnect();
    }
    db.ask(move |store| store.end_copy(&filing, filed)).await?;
    Ok(kept?)
}

/// Nothing is sent to the server until the pause is over.
async fn wait_out(db: &Db, pause: Duration) {
    db.show("paused").await;
    sleep(pause).await;
    // If this fails, the next unlock finds a pause that is over.
    let account = db.account;
    let _ = db
        .ask(move |store| store.set_pause(account, None, since_1970()))
        .await;
}

#[derive(Default)]
struct Round {
    /// The account's state for the user, if all folders were looked at.
    state: Option<String>,
    /// How long until the next move may be sent.
    held: Option<Duration>,
    /// A message was moved.
    moved: bool,
    /// The folders that are up to date.
    folders: VecDeque<(String, Scope)>,
}

/// Brings every folder up to date once, or only those where a change waits and the one with
/// `news`. After any error the next round connects again.
async fn round<M: Mailbox>(
    db: &Db,
    mailbox: &mut M,
    all: bool,
    news: Option<&str>,
) -> Result<Round, Stop> {
    let result = visit(db, mailbox, all, news).await;
    if result.is_err() {
        mailbox.disconnect();
    }
    result
}

// shortcut: folders take turns, so a long first scan holds back the others and their queued
// changes. Interleave them before real mailboxes.
async fn visit<M: Mailbox>(
    db: &Db,
    mailbox: &mut M,
    all: bool,
    news: Option<&str>,
) -> Result<Round, Stop> {
    let account = db.account;
    let mut lost = 0;
    let mut broken = false;
    let mut round = Round::default();
    let folders = call(mailbox.folders()).await?;
    // The login worked. The first round of a large mailbox can take long after this.
    db.show(FETCHING).await;
    for folder in folders {
        let name = folder.clone();
        let scope = db.ask(move |store| store.bind(account, &name)).await?;
        let wanted = all || news == Some(&folder);
        if !wanted && db.ask(move |s| s.outstanding(scope)).await?.is_none() {
            continue;
        }
        let places = call(mailbox.mailboxes(&folder)).await?;
        db.ask(move |store| store.describe(scope, &places)).await?;
        let done = match push(db, mailbox, &folder, scope, false).await {
            Ok((held, moved)) => match pull(db, mailbox, &folder, scope).await {
                // Publishing the scan unblocked the queue. Recheck it before the next poll.
                Ok(true) => push(db, mailbox, &folder, scope, true)
                    .await
                    .map(|(held, later)| (held, moved || later)),
                Ok(false) => Ok((held, moved)),
                Err(stop) => Err(stop),
            },
            // A change that cannot be sent must not stop new mail from arriving.
            Err(stop @ Stop::Server(Failure::Protocol)) => {
                pull(db, mailbox, &folder, scope).await.and(Err(stop))
            }
            stopped => stopped,
        };
        match done {
            // Its messages and queued changes stay. The other folders go on.
            Err(Stop::Server(Failure::AccessLost)) => {
                mailbox.disconnect();
                lost += 1;
            }
            Err(Stop::Server(Failure::Protocol)) => {
                mailbox.disconnect();
                broken = true;
            }
            done => {
                let (held, moved) = done?;
                round.held = round.held.into_iter().chain(held).min();
                round.moved |= moved;
                round.folders.push_back((folder, scope));
            }
        }
    }
    if broken {
        return Err(Failure::Protocol.into());
    }
    if !all {
        return Ok(round);
    }
    let summary = move |store: &mut Store| {
        let mut revision = 0;
        for (scope, _) in store.bound(account)? {
            revision += store.checkpoint(scope)?.revision();
        }
        Ok((revision, store.given_up(account)?))
    };
    let (revision, refused) = db.ask(summary).await?;
    let mut state = format!("synced@{revision}");
    for (name, count) in [("refused", refused), ("no-access", lost)] {
        if count > 0 {
            state += &format!(",{name}-{count}");
        }
    }
    round.state = Some(state);
    Ok(round)
}

/// Fetches and commits pages until the folder is current. Returns whether a scan was published.
async fn pull<M: Mailbox>(
    db: &Db,
    mailbox: &mut M,
    folder: &str,
    scope: Scope,
) -> Result<bool, Stop> {
    let mut scanned = false;
    let mut published = false;
    // Where a comparison continues, and how far it has come.
    let mut after: Option<String> = None;
    let mut reached: Option<String> = None;
    loop {
        // Always from the committed position, never from the last answer.
        let read =
            move |store: &mut Store| Ok((store.checkpoint(scope)?, store.continuation(scope)?));
        let (base, resume) = db.ask(read).await?;
        let stored = match after.take() {
            Some(after) => {
                let window = move |store: &mut Store| store.stored(scope, &after, WINDOW);
                Some(db.ask(window).await?)
            }
            None => None,
        };
        let from = match (base.cursor(), &resume) {
            (Some(cursor), _) => match &stored {
                Some(stored) => Position::Compare { cursor, stored },
                None => Position::Since(cursor),
            },
            (None, Some(token)) => Position::Resume(token),
            (None, None) => Position::Start,
        };
        let started = !matches!(from, Position::Start);
        let next = match call(mailbox.page(folder, from, PAGE)).await {
            Err(Failure::Expired) if started => Next::Rescan,
            batch => commit(db, base.clone(), batch?).await?,
        };
        match next {
            Next::Current => return Ok(published),
            Next::Published => published = true,
            Next::More => {}
            Next::Compare(from) if reached.as_ref() < Some(&from) => {
                reached = Some(from.clone());
                after = Some(from);
            }
            Next::Compare(_) => return Err(Failure::Protocol.into()),
            // One new scan per round, so a server that expires every position cannot loop.
            Next::Rescan if scanned => return Err(Failure::Expired.into()),
            Next::Rescan => {
                scanned = true;
                reached = None;
                mailbox.disconnect();
                db.ask(move |store| store.apply(&base, Page::Reset, &[]))
                    .await?;
            }
        }
    }
}

enum Next {
    Current,
    More,
    Published,
    Compare(String),
    Rescan,
}

async fn commit(db: &Db, base: aether_core::Checkpoint, batch: Batch) -> Result<Next, Stop> {
    let Batch { coverage, changes } = batch;
    let size = |marks: &Marks| -> usize {
        let names = marks.flags.iter().chain(&marks.mailboxes);
        names.map(String::len).sum()
    };
    let bytes: usize = changes
        .iter()
        .map(|(id, item)| {
            id.len()
                + match item {
                    Item::Put(body, _, marks) => body.len() + size(marks),
                    Item::Mark(marks) => size(marks),
                    Item::Gone => 0,
                }
        })
        .sum();
    let long = |(_, item): &(String, Item)| match item {
        Item::Put(
            _,
            Envelope {
                sender, subject, ..
            },
            _,
        ) => sender.len().max(subject.len()) > LABEL,
        _ => false,
    };
    if changes.len() > PAGE || bytes > PAGE_BYTES || changes.iter().any(long) {
        return Err(Failure::Protocol.into());
    }
    let (page, next) = match coverage {
        Coverage::Part(token) => (Page::More(token), Next::More),
        Coverage::Full(cursor) => (Page::Complete(cursor), Next::Published),
        Coverage::Delta { cursor, more } => {
            let next = if more { Next::More } else { Next::Current };
            (Page::Delta(cursor), next)
        }
        Coverage::Compare { cursor, after } => (Page::Delta(cursor), Next::Compare(after)),
    };
    if let Page::Delta(cursor) = &page
        && changes.is_empty()
        && base.cursor() == Some(cursor.as_str())
    {
        // Nothing to store. Promising more without moving would never end.
        return match next {
            Next::More => Err(Failure::Protocol.into()),
            next => Ok(next),
        };
    }
    let step = move |store: &mut Store| {
        let changes: Vec<_> = changes
            .iter()
            .map(|(id, item)| match item {
                Item::Put(body, envelope, marks) => Change::Put {
                    id,
                    body,
                    envelope,
                    marks,
                },
                Item::Mark(marks) => Change::Mark { id, marks },
                Item::Gone => Change::Delete { id },
            })
            .collect();
        match store.apply(&base, page, &changes) {
            Ok(_) => Ok(Ok(next)),
            // Marks for a message that is not here. The same page would fail again forever.
            Err(Error::Conflict) => Ok(Ok(Next::Rescan)),
            Err(Error::InvalidInput) => Ok(Err(Failure::Protocol)),
            Err(error) => Err(error),
        }
    };
    Ok(db.ask(step).await??)
}

/// Sends the folder's queued changes in order, and finds out what became of an uncertain one.
/// Such a change is never sent again. If no check confirms it, it is given up, so that it cannot
/// hold up the others for good (ADR-0019).
async fn push<M: Mailbox>(
    db: &Db,
    mailbox: &mut M,
    folder: &str,
    scope: Scope,
    after_scan: bool,
) -> Result<(Option<Duration>, bool), Stop> {
    let mut moved = false;
    while let Some((operation, state)) = db.ask(move |store| store.outstanding(scope)).await? {
        let id = operation.id;
        let wish = Wish::decode(&operation.payload);
        match state {
            // A new scan has to end first.
            OperationState::Blocked => break,
            // The user can still take it back. A longer wait means that the clock was set back.
            OperationState::Held(until)
                if (1..=HOLD.as_millis()).contains(&left(until).as_millis()) =>
            {
                return Ok((Some(left(until)), moved));
            }
            OperationState::Pending | OperationState::Held(_) => {
                // Uncertain before the first byte leaves, so a lock or crash cannot repeat it.
                db.ask(move |store| store.claim(scope)).await?;
                let sent = async {
                    match &wish {
                        Some(Wish::Flag(change)) => mailbox.write(folder, change).await,
                        Some(Wish::Move(wish)) => mailbox.relocate(folder, wish).await,
                        None => Written::Refused(Refusal::Unsupported),
                    }
                };
                match timeout(CALL_LIMIT, sent).await.unwrap_or(Written::Unknown) {
                    Written::Done => {
                        db.ask(move |store| store.resolve(scope, id)).await?;
                        moved |= matches!(wish, Some(Wish::Move(_)));
                    }
                    Written::Refused(why) => {
                        db.ask(move |store| store.refuse(scope, id, why)).await?;
                    }
                    // Nothing in the queue can be sent from a void position. The reset holds it
                    // until the pull that follows has scanned again.
                    Written::NotSent(Failure::Expired) => {
                        mailbox.disconnect();
                        let reset = move |store: &mut Store| {
                            store.release(scope, id)?;
                            let base = store.checkpoint(scope)?;
                            store.apply(&base, Page::Reset, &[])
                        };
                        db.ask(reset).await?;
                        if after_scan {
                            // A position rebuilt in this round expired again. Back off.
                            return Err(Failure::Expired.into());
                        }
                    }
                    Written::NotSent(failure) => {
                        mailbox.disconnect();
                        db.ask(move |store| store.release(scope, id)).await?;
                        return Err(failure.into());
                    }
                    Written::Unknown => mailbox.disconnect(),
                }
            }
            OperationState::Uncertain { reads, wait } => {
                let Some(wish) = wish.filter(|_| reads < CHECKS) else {
                    let give_up =
                        move |store: &mut Store| store.refuse(scope, id, Refusal::Unconfirmed);
                    db.ask(give_up).await?;
                    continue;
                };
                sleep(wait).await;
                let (reads, wait) = (reads + 1, backoff(reads + 1, random()));
                db.ask(move |store| store.save_check(scope, id, reads, wait))
                    .await?;
                // Never sent again, because the server may still be working on it.
                let happened = async {
                    match &wish {
                        Wish::Flag(change) => {
                            let marks = mailbox.observe(folder, &change.id).await?;
                            Ok(marks.map(|m| m.flags.contains(&change.flag) == change.on))
                        }
                        Wish::Move(wish) => mailbox.relocated(folder, wish).await.map(Some),
                    }
                };
                match call(happened).await {
                    Ok(Some(true)) => {
                        db.ask(move |store| store.resolve(scope, id)).await?;
                        moved |= matches!(wish, Wish::Move(_));
                    }
                    Ok(Some(false)) => {}
                    Ok(None) => {
                        db.ask(move |store| store.refuse(scope, id, Refusal::Gone))
                            .await?;
                    }
                    Err(Failure::Expired | Failure::Protocol) => mailbox.disconnect(),
                    // Also without a connection. The next round spends a check only once the
                    // server has answered something else.
                    Err(failure) => return Err(failure.into()),
                }
            }
        }
    }
    Ok((None, moved))
}

fn left(until: Duration) -> Duration {
    until.saturating_sub(since_1970())
}

/// One folder with invented messages and three mailboxes, as with JMAP. Nothing but the user
/// changes them.
pub struct Synthetic {
    /// Subject and text of the newest one.
    body: &'static str,
    disconnects_left: u32,
    count: u32,
}

const SYNTHETIC_CURSOR: &str = "synthetic-v1";
const SYNTHETIC_REFUSES: &str = "synthetic beta";
/// The files of the letter. The second one is long, and the third would like to go elsewhere.
const SYNTHETIC_FILES: [(&str, &str, u64); 3] = [
    ("Programme.txt", "text/plain", 1200),
    ("Pictures of the year.zip", "application/zip", 20_000_000),
    ("../../.profile", "application/octet-stream", 26),
];
/// Its picture and its link lead nowhere, and nothing may ask for them.
const SYNTHETIC_HTML: &str = r##"<body style="background:#fdf6e3;color:#333;font-family:sans-serif">
<h1 style="color:#b57614">The Weekly Letter</h1>
<img src="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='90' height='30'%3E%3Crect width='90' height='30' fill='%23427b58'/%3E%3C/svg%3E" alt="A green box">
<img src="https://example.test/tracker.png" alt="A picture that is not loaded">
<p>An invented letter with <b>bold text</b> and <a href="https://example.test/more">a link</a>.</p>
<table border="1" cellpadding="6"><tr><th>Day</th><th>Topic</th></tr><tr><td>Monday</td><td>Walruses</td></tr></table>"##;

impl Synthetic {
    /// The newest message of the second account refuses, so that one can see how that looks.
    fn accept(&self, id: &str) -> Written {
        match (self.body, id) {
            (SYNTHETIC_REFUSES, "1") => Written::Refused(Refusal::Forbidden),
            _ => Written::Done,
        }
    }

    /// Message `n`, counted from the newest. Each is 47 minutes older than the one before.
    fn message(&self, n: u32) -> (String, Item) {
        const SENDERS: [&str; 5] = [
            "Synthetic <synthetic@example.test>",
            "Jürgen Weiß <juergen@example.test>",
            "\"山田 花子\" <hanako@example.test>",
            "nobody@example.test",
            "The Weekly Letter of an Association with a Very Long Name <letter@example.test>",
        ];
        const TOPICS: [&str; 4] = [
            "Minutes of the meeting",
            "Your order has been shipped",
            "Re: Größe und Farbe",
            "A subject that is too long for one line, so the list has to cut it off somewhere",
        ];
        // The accounts get different mail, a minute apart.
        let shift = if n == 0 { 0 } else { self.body.len() };
        let index = n as usize + shift;
        let (subject, body) = match n {
            0 => (self.body.to_owned(), self.body.to_owned()),
            _ => {
                let subject = format!("{} #{n}", TOPICS[index % TOPICS.len()]);
                let line = "This text is invented. It is long enough to need more than one line.";
                let body = format!(
                    "{subject}\n\n{}",
                    format!("{line} {line}\n\n").repeat(1 + index % 9)
                );
                (subject, body)
            }
        };
        let envelope = Envelope {
            sender: SENDERS[index % SENDERS.len()].into(),
            subject,
            received: 1_798_000_000 - i64::from(n) * 47 * 60 - shift as i64 * 60,
        };
        let mut marks = Marks {
            mailboxes: ["inbox".to_owned()].into(),
            ..Marks::default()
        };
        if n % 3 == 1 {
            marks.flags.insert("$seen".into());
        }
        ((n + 1).to_string(), Item::Put(body, envelope, marks))
    }
}

impl Synthetic {
    fn body(&self, id: &str) -> Option<Body> {
        let message = self.message(id.parse::<u32>().ok()?.checked_sub(1)?);
        let (_, Item::Put(body, envelope, _)) = message else {
            return None;
        };
        let text = vec![(body, false)];
        let letter = envelope.sender.contains("letter@");
        let attachments = match letter {
            true => SYNTHETIC_FILES.map(synthetic_file).into(),
            false => Vec::new(),
        };
        Some(Body::Parts(Parts {
            text,
            attachments,
            html: letter
                .then(|| SYNTHETIC_HTML.to_owned())
                .into_iter()
                .collect(),
            ..Parts::default()
        }))
    }
}

fn synthetic_file((name, kind, size): (&str, &str, u64)) -> Attachment {
    Attachment {
        name: name.into(),
        kind: kind.into(),
        size: Some(size),
    }
}

impl Mailbox for Synthetic {
    async fn folders(&mut self) -> Result<Vec<String>, Failure> {
        if self.disconnects_left > 0 {
            self.disconnects_left -= 1;
            return Err(Failure::Interrupted);
        }
        Ok(vec!["INBOX".into()])
    }

    async fn page(&mut self, _: &str, from: Position<'_>, limit: usize) -> Result<Batch, Failure> {
        let cursor = SYNTHETIC_CURSOR.to_owned();
        let start = match from {
            Position::Start => 0,
            Position::Resume(token) => token.parse().map_err(|_| Failure::Expired)?,
            Position::Since(SYNTHETIC_CURSOR) => {
                return Ok(Batch {
                    coverage: Coverage::Delta {
                        cursor,
                        more: false,
                    },
                    changes: Vec::new(),
                });
            }
            _ => return Err(Failure::Expired),
        };
        let messages = (start..self.count).take(limit);
        let changes: Vec<_> = messages.map(|n| self.message(n)).collect();
        let end = start + changes.len() as u32;
        Ok(Batch {
            coverage: match end < self.count {
                true => Coverage::Part(end.to_string()),
                false => Coverage::Full(cursor),
            },
            changes,
        })
    }

    async fn mailboxes(&mut self, _: &str) -> Result<Vec<Place>, Failure> {
        let places = [("inbox", "Inbox"), ("archive", ARCHIVE), ("trash", "Trash")];
        let place = |(role, name): (&str, &str)| Place {
            remote: role.into(),
            name: name.into(),
            role: Some(role.into()),
        };
        Ok(places.map(place).into())
    }

    async fn write(&mut self, _: &str, change: &Mutation) -> Written {
        self.accept(&change.id)
    }

    async fn relocate(&mut self, _: &str, wish: &Move) -> Written {
        self.accept(&wish.id)
    }

    async fn observe(&mut self, _: &str, _: &str) -> Result<Option<Marks>, Failure> {
        Err(Failure::Protocol)
    }

    async fn bodies(
        &mut self,
        _: &str,
        ids: &[String],
        _: u32,
    ) -> Result<Vec<(String, Body)>, Failure> {
        let body = |id: &String| Some((id.clone(), self.body(id)?));
        Ok(ids.iter().filter_map(body).collect())
    }

    async fn files(&mut self, _: &str, id: &str) -> Result<Option<Vec<File>>, Failure> {
        let Some(Body::Parts(parts)) = self.body(id) else {
            return Ok(None);
        };
        let file = |(n, attachment): (usize, Attachment)| File {
            most: attachment.size.unwrap_or(0),
            attachment,
            cid: None,
            part: n.to_string(),
        };
        let files = parts.attachments.into_iter().enumerate();
        Ok(Some(files.map(file).collect()))
    }

    async fn piece(
        &mut self,
        _: &str,
        _: &str,
        part: &str,
        from: u64,
    ) -> Result<Option<Piece>, Failure> {
        // As long as a server could take, so that one can see how that looks.
        sleep(Duration::from_millis(150)).await;
        let file = part
            .parse()
            .ok()
            .and_then(|n: usize| SYNTHETIC_FILES.get(n));
        let Some((_, _, size)) = file else {
            return Ok(None);
        };
        let end = from.saturating_add(PIECE as u64).min(*size);
        Ok(Some(Piece {
            bytes: (from..end).map(|n| b'a' + (n % 26) as u8).collect(),
            next: (end < *size).then_some(end),
            damaged: false,
        }))
    }

    fn disconnect(&mut self) {}
}

/// The two fixture accounts. The second fails twice before it answers.
pub fn synthetic(count: u32) -> Vec<(u64, Synthetic)> {
    let account = |body, disconnects_left| Synthetic {
        body,
        disconnects_left,
        count,
    };
    vec![
        (1, account("synthetic alpha", 0)),
        (2, account(SYNTHETIC_REFUSES, 2)),
    ]
}

#[cfg(test)]
mod tests;
