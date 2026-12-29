//! Answers questions about mail on mail.sock, from a second connection to the profile (ADR-0018),
//! and queues changes of two flags (ADR-0019) and moves to the archive or the trash (ADR-0020), and
//! from there back to the inbox or away for good (ADR-0021). Files inside a message are handed over
//! from the server in pieces and kept nowhere (ADR-0023). Pictures from the internet are loaded for
//! whoever shows the message (ADR-0033). Drafts are kept here until they are sent (ADR-0026). The
//! dates of the calendars are calculated here (ADR-0034).
//! Any program of the user may ask while Aether is unlocked. A lock closes all of it.
//!
//! Both directions carry JSON with its length in front, as four big-endian bytes. A connection
//! has one question and one answer at a time. Only the content of a file is not JSON. It follows
//! the answer in the same way, or the question if it is for a draft.
use crate::{
    calendar, hold,
    mailbox::{Bell, Failure, File, Found, HOLD, Job, Piece, Want, Wishes},
    outbox::since_1970,
    pictures,
    session::Event,
    tls,
    writing::{self, Answer as To, Unfit},
};
use aether_calendar::jiff::tz::TimeZone;
use aether_core::Scope;
use aether_ipc::{
    GONE, INTERRUPTED, PROTOCOL, SEEN, STARRED, TOO_LARGE, UNREACHABLE, invalid, name, receive,
    send, send_bytes,
};
use aether_storage::{
    Asked, Attachment, Departing, Draft, DraftFile, Envelope, Error, Goal, Heading, Interrupter,
    Listed, MAX_ATTEMPTS, Move, Mutation, Outgoing, Reader, RecipientState, RecipientStatus,
    Resolution, Row, Saved, Shown, Spot, State, Store,
};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    io::Errno,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc as std_mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};
use tokio_rustls::rustls::ClientConfig;

/// A window has two, one more while it saves a file, and six while it loads pictures.
const CLIENTS: usize = 16;
/// The text of a draft can be 1 MiB, and JSON writes some signs with six.
const QUESTION: usize = 8 << 20;
/// Most of a file for a draft at once.
const FILL: usize = 1 << 20;
/// Messages in one answer about an order, and in one question for rows.
const ORDER: usize = 65_536;
const ROWS: usize = 200;
/// Shortest time between two answers that say something changed. A first sync commits many pages
/// a second.
const PACE: Duration = Duration::from_millis(500);
/// How long a question about a file waits until the account's task has time for it. Longer than the
/// longest wait after a broken connection.
const PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 70 });

/// What one unlocked profile lets others read, and the way for their changes.
pub struct Desk {
    reader: Mutex<Option<Reader>>,
    interrupter: Interrupter,
    /// `None` once it is closed.
    clients: Mutex<Option<BTreeMap<u64, Client>>>,
    /// Differs after every change to the mail. Starts again with every unlock.
    revision: AtomicU64,
    /// To the storage thread, the only one that writes.
    events: mpsc::Sender<Event>,
    /// Wakes the task of an account.
    wishes: Mutex<BTreeMap<u64, Arc<Wishes>>>,
    /// How the last download of each calendar went.
    feeds: Mutex<BTreeMap<u64, String>>,
    /// For the servers of pictures, from the first one on.
    trusted: OnceLock<Option<Arc<ClientConfig>>>,
}

struct Client {
    socket: UnixStream,
    /// A byte here wakes a client that waits for a change.
    wake: UnixStream,
}

enum Fault {
    Invalid,
    Storage,
    /// What the client is told about the server.
    Server(&'static str),
}

impl From<Error> for Fault {
    fn from(error: Error) -> Self {
        match error {
            Error::InvalidInput | Error::Conflict => Self::Invalid,
            _ => Self::Storage,
        }
    }
}

type Answer = Result<Value, Fault>;

pub fn refuse(socket: &UnixStream, why: &str) -> io::Result<()> {
    send(socket, &json!({"error":why}))
}

/// Names a message as the server does, because a number can later be another message's.
fn message(question: &Value) -> Result<(Scope, String), Fault> {
    let number = |name: &str| question[name].as_u64().ok_or(Fault::Invalid);
    let scope = Scope {
        account: number("account")?,
        id: number("folder")?,
    };
    let id = question["remote"].as_str().ok_or(Fault::Invalid)?;
    Ok((scope, id.to_owned()))
}

fn numbers(value: &Value, most: usize) -> Result<Vec<i64>, Fault> {
    let list = value.as_array().filter(|list| list.len() <= most);
    let list = list.ok_or(Fault::Invalid)?.iter();
    list.map(|n| n.as_i64().ok_or(Fault::Invalid)).collect()
}

type Key = fn(&Envelope, &BTreeSet<String>) -> String;

/// What a list is sorted by.
fn key(by: &Value) -> Result<Key, Fault> {
    Ok(match by.as_str() {
        Some("unread") => |_, flags| if flags.contains(SEEN) { "1" } else { "0" }.into(),
        Some("sender") => |envelope, _| name(&envelope.sender).to_lowercase(),
        Some("subject") => |envelope, _| writing::topic(&envelope.subject).to_lowercase(),
        _ => return Err(Fault::Invalid),
    })
}

fn mailbox(mailbox: Listed) -> Value {
    let Listed {
        id,
        account,
        name,
        role,
    } = mailbox;
    json!({"id":id,"account":account,"name":name,"role":role})
}

fn row(row: Row, attachments: bool) -> Value {
    let Row {
        id,
        account,
        folder,
        remote,
        envelope,
        flags,
        attached,
    } = row;
    let mut value = json!({"id":id,"account":account,"folder":folder,"remote":remote,"sender":envelope.sender,
        "subject":envelope.subject,"received":envelope.received,"flags":flags});
    if attachments {
        value["attached"] = json!(attached);
    }
    value
}

fn attachment(one: Attachment) -> Value {
    let Attachment { name, kind, size } = one;
    json!({"name":name,"kind":kind,"size":size})
}

fn file(file: File, inline: bool) -> Value {
    let File {
        attachment: one,
        cid,
        part,
        most,
    } = file;
    let mut value = attachment(one);
    (value["part"], value["most"]) = (json!(part), json!(most));
    if inline {
        value["cid"] = json!(cid);
    }
    value
}

/// Until something happens or the time is up, or with an error once the client is gone.
fn sleep(socket: &UnixStream, mut woken: &UnixStream, most: Option<Duration>) -> io::Result<()> {
    let mut waiting = [
        PollFd::new(socket, PollFlags::IN),
        PollFd::new(woken, PollFlags::IN),
    ];
    let most = most.map(Timespec::try_from).transpose();
    match poll(&mut waiting, most.map_err(|_| invalid())?.as_ref()) {
        Err(Errno::INTR) => return Ok(()),
        ready => ready?,
    };
    // Nothing may be sent before the answer, so the client is gone.
    if !waiting[0].revents().is_empty() {
        return Err(invalid());
    }
    let _ = woken.read(&mut [0; 64]);
    Ok(())
}

fn shown(shown: Shown) -> Value {
    let Shown {
        text,
        state,
        html,
        attachments,
    } = shown;
    let state = match state {
        State::Waiting => "waiting",
        State::Whole => "whole",
        State::Cut => "cut",
        State::Unreadable => "unreadable",
    };
    let attachments = attachments.into_iter().map(attachment);
    json!({"text":text,"state":state,"html":html,
        "attachments":attachments.collect::<Vec<_>>()})
}

fn heading(heading: Heading) -> Value {
    let Heading {
        id,
        account,
        to,
        subject,
        edited,
    } = heading;
    json!({"id":id,"account":account,"to":to,"subject":subject,"edited":edited})
}

fn draft(draft: Draft) -> Value {
    let Draft {
        account,
        to,
        cc,
        bcc,
        subject,
        body,
        answers,
        references,
    } = draft;
    json!({"account":account,"to":to,"cc":cc,"bcc":bcc,"subject":subject,"body":body,
        "answers":answers,"references":references})
}

fn saved(saved: Saved) -> Value {
    let file = |file: DraftFile| {
        let DraftFile {
            id,
            name,
            kind,
            size,
            whole,
        } = file;
        json!({"id":id,"name":name,"kind":kind,"size":size,"whole":whole})
    };
    let files: Vec<_> = saved.files.into_iter().map(file).collect();
    json!({"draft":draft(saved.draft),"revision":saved.revision,"files":files})
}

fn departing(one: Departing) -> Value {
    let untouched = one.untouched();
    let recipient = |one: RecipientStatus| {
        let state = match one.state {
            RecipientState::Queued => "queued",
            RecipientState::Accepted => "accepted",
            RecipientState::Refused => "refused",
            RecipientState::Deferred => "deferred",
            RecipientState::Unknown => "unknown",
            RecipientState::Canceled => "canceled",
        };
        let stopped = one.state == RecipientState::Deferred && one.attempts >= MAX_ATTEMPTS;
        json!({"address":one.address,"state":state,"sending":one.sending,"due":one.due,
            "code":one.code,"stopped":stopped})
    };
    let recipients: Vec<_> = one.recipients.into_iter().map(recipient).collect();
    let mut value = heading(one.heading);
    value["recipients"] = json!(recipients);
    value["uncopied"] = json!(one.uncopied);
    value["untouched"] = json!(untouched);
    value
}

/// What was typed, as a client sends it.
fn typed(typed: &Value) -> Result<Draft, Fault> {
    let text = |name: &str| {
        let text = typed[name].as_str().ok_or(Fault::Invalid)?;
        Ok::<_, Fault>(text.to_owned())
    };
    Ok(Draft {
        account: typed["account"].as_u64().ok_or(Fault::Invalid)?,
        to: text("to")?,
        cc: text("cc")?,
        bcc: text("bcc")?,
        subject: text("subject")?,
        body: text("body")?,
        answers: text("answers")?,
        references: text("references")?,
    })
}

/// For questions where only a size can be invalid.
fn too_large(fault: Fault) -> Fault {
    match fault {
        Fault::Invalid => Fault::Server(TOO_LARGE),
        fault => fault,
    }
}

impl Desk {
    pub fn new(reader: Reader, events: mpsc::Sender<Event>) -> Self {
        Self {
            interrupter: reader.interrupter(),
            reader: Mutex::new(Some(reader)),
            clients: Mutex::new(Some(BTreeMap::new())),
            revision: AtomicU64::new(0),
            events,
            wishes: Mutex::default(),
            feeds: Mutex::default(),
            trusted: OnceLock::new(),
        }
    }

    /// Tells the account's task what the user wants.
    pub fn wishes(&self, account: u64) -> Arc<Wishes> {
        hold(&self.wishes).entry(account).or_default().clone()
    }

    /// Says how a calendar is doing.
    pub fn tell(&self, calendar: u64, state: &str) {
        let before = hold(&self.feeds).insert(calendar, state.into());
        if before.as_deref() != Some(state) {
            self.notify();
        }
    }

    /// What was told about the calendars.
    pub fn told(&self) -> BTreeMap<u64, String> {
        hold(&self.feeds).clone()
    }

    /// Serves a client whose user was checked, on a thread of its own.
    pub fn admit(self: &Arc<Self>, mut socket: UnixStream) -> io::Result<()> {
        let (wake, woken) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        woken.set_nonblocking(true)?;
        let bell = wake.try_clone()?;
        let client = Client {
            socket: socket.try_clone()?,
            wake,
        };
        let admitted = match &mut *hold(&self.clients) {
            None => Err("locked"),
            Some(clients) if clients.len() >= CLIENTS => Err("busy"),
            Some(clients) => {
                let id = clients.last_key_value().map_or(0, |(id, _)| id + 1);
                clients.insert(id, client);
                Ok(id)
            }
        };
        let id = match admitted {
            Ok(id) => id,
            Err(why) => return refuse(&socket, why),
        };
        let desk = self.clone();
        let talk = move || {
            // An error only ends this connection.
            let _ = desk.talk(&mut socket, &woken, &bell);
            desk.leave(id);
        };
        let started = thread::Builder::new().name("reading".into()).spawn(talk);
        started.map(drop).inspect_err(|_| self.leave(id))
    }

    fn leave(&self, id: u64) {
        if let Some(clients) = &mut *hold(&self.clients) {
            clients.remove(&id);
        }
    }

    /// Tells those who wait that the mail changed.
    pub fn notify(&self) {
        self.revision.fetch_add(1, Ordering::SeqCst);
        for client in hold(&self.clients).iter().flat_map(BTreeMap::values) {
            // If it is full, the client will wake up anyway.
            let _ = (&client.wake).write(&[0]);
        }
    }

    /// Ends every connection and closes the reader, in the middle of a question if need be.
    pub fn close(&self) {
        for client in hold(&self.clients).take().unwrap_or_default().values() {
            let _ = client.socket.shutdown(Shutdown::Both);
        }
        while self.reader.try_lock().is_err() && !self.reader.is_poisoned() {
            // One interrupt can fall between two statements and do nothing.
            self.interrupter.interrupt();
            thread::sleep(Duration::from_millis(1));
        }
        drop(hold(&self.reader).take());
    }

    fn talk(
        &self,
        socket: &mut UnixStream,
        woken: &UnixStream,
        bell: &UnixStream,
    ) -> io::Result<()> {
        let mut told = None;
        loop {
            let mut content = None;
            // Whatever is no JSON becomes null, which is no question.
            let question: Value =
                serde_json::from_slice(&receive(socket, QUESTION, None)?).unwrap_or_default();
            let answer = match question["ask"].as_str() {
                Some("change") => match question["since"].as_u64() {
                    Some(since) => Ok(self.change(since, socket, woken, &mut told)?),
                    None => Err(Fault::Invalid),
                },
                Some("files" | "piece") => match self.file(&question, socket, woken, bell)? {
                    Ok(Found::Files(files)) => {
                        let inline = question["inline"] == true;
                        let files: Vec<_> =
                            files.into_iter().map(|one| file(one, inline)).collect();
                        let mut reply = json!({"files":files});
                        if inline {
                            reply["inline"] = json!(true);
                        }
                        Ok(reply)
                    }
                    Ok(Found::Piece(piece)) => {
                        let Piece {
                            bytes,
                            next,
                            damaged,
                        } = piece;
                        content = Some(bytes);
                        Ok(json!({"next":next,"damaged":damaged}))
                    }
                    Err(fault) => Err(fault),
                },
                Some("picture") => match self.picture(&question, socket)? {
                    Ok(picture) => {
                        content = Some(picture);
                        Ok(json!({}))
                    }
                    Err(fault) => Err(fault),
                },
                Some("days") => self.days(&question),
                Some("event") => self.event(&question),
                Some("fetch") => self.fetch(&question),
                Some("flag") => self.flag(&question),
                Some("move") => self.relocate(&question),
                Some("destroy") => self.destroy(&question),
                Some("undo") => self.take_back(&question),
                Some("dismiss") => self.dismiss(&question),
                Some("save") => self.save(&question),
                Some("attach") => self.attach(&question),
                Some("fill") => {
                    let content = receive(socket, FILL, Some(Duration::from_secs(2)))?;
                    self.fill(&question, content)
                }
                Some("detach") => self.detach(&question),
                Some("discard") => self.discard(&question),
                Some("send") => self.send(&question),
                Some("recall") => self.recall(&question),
                Some("decide") => self.decide(&question),
                Some("sender") => self.sender(&question),
                _ => self.answer(&question),
            };
            match answer {
                Ok(answer) => send(socket, &answer)?,
                Err(Fault::Invalid) => refuse(socket, "invalid")?,
                Err(Fault::Storage) => refuse(socket, "storage")?,
                Err(Fault::Server(why)) => refuse(socket, why)?,
            }
            if let Some(content) = content {
                send_bytes(socket, &content)?;
            }
        }
    }

    /// Returns once the revision is not `since`, or with an error once the client is gone.
    fn change(
        &self,
        since: u64,
        socket: &UnixStream,
        woken: &UnixStream,
        told: &mut Option<Instant>,
    ) -> io::Result<Value> {
        while self.revision.load(Ordering::SeqCst) == since {
            sleep(socket, woken, None)?;
        }
        if let Some(early) = told.and_then(|told| PACE.checked_sub(told.elapsed())) {
            thread::sleep(early);
        }
        *told = Some(Instant::now());
        Ok(json!({"revision":self.revision.load(Ordering::SeqCst)}))
    }

    /// Has the account's task ask the server about files, and waits for that. An error means that
    /// the client is gone.
    fn file(
        &self,
        question: &Value,
        socket: &UnixStream,
        woken: &UnixStream,
        bell: &UnixStream,
    ) -> io::Result<Result<Found, Fault>> {
        let Ok((scope, id)) = message(question) else {
            return Ok(Err(Fault::Invalid));
        };
        let piece = match (question["part"].as_str(), question["from"].as_u64()) {
            _ if question["ask"] == "files" => None,
            (Some(part), Some(from)) => Some((part.to_owned(), from)),
            _ => return Ok(Err(Fault::Invalid)),
        };
        let unreachable = Ok(Err(Fault::Server(UNREACHABLE)));
        let Some(wishes) = hold(&self.wishes).get(&scope.account).cloned() else {
            return unreachable;
        };
        let (answer, mut answered) = oneshot::channel();
        let taken = Arc::new(AtomicBool::new(false));
        wishes.want(Want {
            scope,
            id,
            piece,
            answer,
            taken: taken.clone(),
            bell: Bell(bell.try_clone()?),
        });
        let until = Instant::now() + PATIENCE;
        let given = loop {
            match answered.try_recv() {
                Ok(given) => break given,
                // The task has ended, or a lock ended it.
                Err(oneshot::error::TryRecvError::Closed) => return unreachable,
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
            // Then it answers within the time that a server has.
            let left = match taken.load(Ordering::SeqCst) {
                true => None,
                false => Some(until.saturating_duration_since(Instant::now())),
            };
            if left == Some(Duration::ZERO) {
                return unreachable;
            }
            sleep(socket, woken, left)?;
        };
        Ok(match given {
            Ok(Some(found)) => Ok(found),
            Ok(None) | Err(Failure::Expired | Failure::AccessLost) => Err(Fault::Server(GONE)),
            Err(Failure::Protocol) => Err(Fault::Server(PROTOCOL)),
            Err(Failure::LoginRefused) => return unreachable,
            Err(Failure::Interrupted | Failure::Untrusted | Failure::Paused(_)) => {
                Err(Fault::Server(INTERRUPTED))
            }
        })
    }

    /// Loads a picture that stands in a message. An error means that the client is gone.
    fn picture(&self, question: &Value, socket: &UnixStream) -> io::Result<Result<Vec<u8>, Fault>> {
        let address = match self.address(question) {
            Ok(address) => address,
            Err(fault) => return Ok(Err(fault)),
        };
        let trusted = self.trusted.get_or_init(|| tls::trust().ok());
        let picture = match trusted {
            Some(trusted) => pictures::fetch(trusted, &address, socket)?,
            None => None,
        };
        Ok(picture.ok_or(Fault::Server(UNREACHABLE)))
    }

    fn address(&self, question: &Value) -> Result<String, Fault> {
        let message = question["message"].as_i64().ok_or(Fault::Invalid)?;
        let number = question["number"].as_u64().ok_or(Fault::Invalid)?;
        let reader = hold(&self.reader);
        let reader = reader.as_ref().ok_or(Fault::Storage)?;
        let html = numbered(reader, message)?;
        let mut addresses = html.map(|(_, addresses)| addresses).unwrap_or_default();
        match usize::try_from(number) {
            Ok(number) if number < addresses.len() => Ok(addresses.swap_remove(number)),
            _ => Err(Fault::Server(GONE)),
        }
    }

    /// Runs a step on the storage thread. Once this returns, the step is durable.
    fn store<T: Send + 'static>(
        &self,
        step: impl FnOnce(&mut Store) -> aether_storage::Result<T> + Send + 'static,
    ) -> Result<T, Fault> {
        self.run(Event::Store, step)
    }

    /// The same without telling those who wait for a change.
    fn keep<T: Send + 'static>(
        &self,
        step: impl FnOnce(&mut Store) -> aether_storage::Result<T> + Send + 'static,
    ) -> Result<T, Fault> {
        self.run(Event::Quiet, step)
    }

    fn run<T: Send + 'static>(
        &self,
        event: impl FnOnce(Job) -> Event,
        step: impl FnOnce(&mut Store) -> aether_storage::Result<T> + Send + 'static,
    ) -> Result<T, Fault> {
        let (answer, answered) = std_mpsc::sync_channel(1);
        let job: Job = Box::new(move |store| {
            let _ = answer.send(step(store));
        });
        // A lock drops the job unanswered.
        let _ = self.events.blocking_send(event(job));
        Ok(answered.recv().map_err(|_| Fault::Storage)??)
    }

    fn wake(&self, account: u64) {
        if let Some(wishes) = hold(&self.wishes).get(&account) {
            wishes.change();
        }
    }

    /// The user looks at a message whose text or HTML is not all there.
    fn fetch(&self, question: &Value) -> Answer {
        let (scope, id) = message(question)?;
        if let Some(wishes) = hold(&self.wishes).get(&scope.account) {
            wishes.open(scope, id);
        }
        Ok(json!({}))
    }

    fn flag(&self, question: &Value) -> Answer {
        let (scope, id) = message(question)?;
        let change = Mutation {
            id,
            flag: question["flag"].as_str().ok_or(Fault::Invalid)?.to_owned(),
            on: question["on"].as_bool().ok_or(Fault::Invalid)?,
        };
        if ![SEEN, STARRED].contains(&&*change.flag) {
            return Err(Fault::Invalid);
        }
        let stored = self.store(move |store| store.set_flag(scope, &change))?;
        if stored {
            self.wake(scope.account);
        }
        Ok(json!({"stored":stored}))
    }

    fn relocate(&self, question: &Value) -> Answer {
        let (scope, id) = message(question)?;
        let role = question["to"].as_str();
        // Deleting for good has its own question, so that no wrong word here can do it.
        let to = [Goal::Archive, Goal::Trash, Goal::Inbox];
        let to = to.into_iter().find(|to| Some(to.role()) == role);
        self.send_away(scope, id, to.ok_or(Fault::Invalid)?)
    }

    fn destroy(&self, question: &Value) -> Answer {
        let (scope, id) = message(question)?;
        self.send_away(scope, id, Goal::Nowhere)
    }

    fn send_away(&self, scope: Scope, id: String, to: Goal) -> Answer {
        let until = since_1970() + HOLD;
        let asked = self.store(move |store| store.set_move(scope, &Move { id, to }, until))?;
        Ok(match asked {
            Asked::Stored => {
                self.wake(scope.account);
                json!({"stored":true})
            }
            Asked::Gone => json!({"stored":false}),
            Asked::NoPlace(folders) => json!({"stored":false,"folders":folders}),
        })
    }

    fn take_back(&self, question: &Value) -> Answer {
        let (scope, id) = message(question)?;
        let undone = self.store(move |store| store.take_back(scope, &id))?;
        Ok(json!({"undone":undone}))
    }

    /// The user has seen that these changes were given up.
    fn dismiss(&self, question: &Value) -> Answer {
        let last = question["last"].as_i64().ok_or(Fault::Invalid)?;
        self.store(move |store| store.dismiss(last))?;
        Ok(json!({}))
    }

    /// Keeps what was typed. A window does this after every pause, so others only hear of it when
    /// there is one draft more.
    fn save(&self, question: &Value) -> Answer {
        let over = match (&question["draft"], question["revision"].as_i64()) {
            (Value::Null, _) => None,
            (id, Some(revision)) => Some((id.as_i64().ok_or(Fault::Invalid)?, revision)),
            _ => return Err(Fault::Invalid),
        };
        let typed = typed(&question["typed"])?;
        let now = since_1970().as_secs();
        let kept = self.keep(move |store| store.save_draft(over, &typed, now));
        let (id, revision) = kept.map_err(too_large)?;
        if over.is_none_or(|(over, _)| over != id) {
            self.notify();
        }
        Ok(json!({"draft":id,"revision":revision}))
    }

    /// Announces a file, whose content follows in pieces.
    fn attach(&self, question: &Value) -> Answer {
        let draft = question["draft"].as_i64().ok_or(Fault::Invalid)?;
        let name = question["name"].as_str().ok_or(Fault::Invalid)?.to_owned();
        let kind = question["kind"].as_str().ok_or(Fault::Invalid)?.to_owned();
        let size = question["size"].as_u64().ok_or(Fault::Invalid)?;
        let file = self.keep(move |store| store.attach(draft, &name, &kind, size));
        Ok(json!({"file":file.map_err(too_large)?}))
    }

    fn fill(&self, question: &Value, content: Vec<u8>) -> Answer {
        let file = question["file"].as_i64().ok_or(Fault::Invalid)?;
        let from = question["from"].as_u64().ok_or(Fault::Invalid)?;
        let next = self.keep(move |store| store.fill(file, from, &content))?;
        Ok(json!({"next":next}))
    }

    fn detach(&self, question: &Value) -> Answer {
        let file = question["file"].as_i64().ok_or(Fault::Invalid)?;
        let done = self.keep(move |store| store.detach(file))?;
        Ok(json!({"done":done}))
    }

    /// Throws a draft away, or brings it back within the time that a move has.
    fn discard(&self, question: &Value) -> Answer {
        let draft = question["draft"].as_i64().ok_or(Fault::Invalid)?;
        let on = question["on"].as_bool().ok_or(Fault::Invalid)?;
        let when = on.then(|| (since_1970() + HOLD).as_secs());
        let done = self.store(move |store| store.throw_away(draft, when))?;
        Ok(json!({"done":done}))
    }

    /// Builds the message of a draft and puts it into the outbox, in one step.
    fn send(&self, question: &Value) -> Answer {
        let draft = question["draft"].as_i64().ok_or(Fault::Invalid)?;
        let revision = question["revision"].as_i64().ok_or(Fault::Invalid)?;
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|_| Fault::Storage)?;
        let sent = self.store(
            move |store| match send_draft(store, draft, revision, nonce) {
                Ok(sent) => Ok(Ok(sent)),
                Err(Unsent::Unfit(unfit)) => Ok(Err(unfit)),
                Err(Unsent::Storage(error)) => Err(error),
            },
        )?;
        let unfit = match sent {
            Ok(None) => return Ok(json!({"sent":false})),
            Ok(Some(account)) => {
                self.post(account);
                return Ok(json!({"sent":true}));
            }
            Err(unfit) => unfit,
        };
        Ok(match unfit {
            Unfit::Address(wrong) => json!({"sent":false,"why":"address","address":wrong}),
            Unfit::Nobody => json!({"sent":false,"why":"nobody"}),
            Unfit::File => json!({"sent":false,"why":"file"}),
            Unfit::TooLarge => json!({"sent":false,"why":TOO_LARGE}),
            Unfit::Other => json!({"sent":false,"why":"other"}),
        })
    }

    /// The account's task sends its mail.
    fn post(&self, account: u64) {
        if let Some(wishes) = hold(&self.wishes).get(&account) {
            wishes.send();
        }
    }

    /// Makes a sent draft a draft again, as long as nobody may have it, or without those who do.
    fn recall(&self, question: &Value) -> Answer {
        let draft = question["draft"].as_i64().ok_or(Fault::Invalid)?;
        let undone = self.store(move |store| store.reopen(draft, writing::without))?;
        Ok(json!({"undone":undone}))
    }

    /// What the user knows or wants about a message that did not reach everybody.
    fn decide(&self, question: &Value) -> Answer {
        let draft = question["draft"].as_i64().ok_or(Fault::Invalid)?;
        let resolution = match question["how"].as_str() {
            Some("sent") => Resolution::MarkSent,
            Some("cancel") => Resolution::Cancel,
            Some("again") => Resolution::SendAgain,
            _ => return Err(Fault::Invalid),
        };
        let decide = move |store: &mut Store| {
            let account = store.draft(draft)?.map(|saved| saved.draft.account);
            let done = store.decide(draft, resolution, since_1970().as_secs())?;
            Ok(account.filter(|_| done))
        };
        let account = self.store(decide)?;
        if let Some(account) = account {
            self.post(account);
        }
        Ok(json!({"done":account.is_some()}))
    }

    /// Changes the name that recipients see, or whether Aether files the copies of sent mail.
    fn sender(&self, question: &Value) -> Answer {
        let account = question["account"].as_u64().ok_or(Fault::Invalid)?;
        let (name, copies) = (&question["name"], &question["copies"]);
        if !(name.is_null() || name.is_string()) || !(copies.is_null() || copies.is_boolean()) {
            return Err(Fault::Invalid);
        }
        let (name, copies) = (name.as_str().map(str::to_owned), copies.as_bool());
        let change = move |store: &mut Store| store.set_sender(account, name.as_deref(), copies);
        Ok(json!({"stored":self.store(change)?}))
    }

    /// The dates of the calendars within a time. The reader is free again before they are
    /// calculated, so that nobody waits for that.
    fn days(&self, question: &Value) -> Answer {
        let time = calendar::window(question["from"].as_i64(), question["until"].as_i64());
        let time = time.ok_or(Fault::Invalid)?;
        let revision = self.revision.load(Ordering::SeqCst);
        let (calendars, events) = {
            let reader = hold(&self.reader);
            let reader = reader.as_ref().ok_or(Fault::Storage)?;
            let events = match time.0 < time.1 {
                true => reader.events(time.0.as_second())?,
                false => Vec::new(),
            };
            (reader.calendars()?, events)
        };
        let locked = || hold(&self.clients).is_none();
        let days = calendar::days(&calendars, &events, time, &TimeZone::system(), locked);
        let calendar::Days { dates, more, lost } = days.ok_or(Fault::Storage)?;
        let told = self.told();
        let state = |id| told.get(&id).cloned().unwrap_or_default();
        Ok(
            json!({"revision":revision,"calendars":calendar::list(&calendars, state),
            "dates":dates,"more":more,"lost":lost}),
        )
    }

    /// One date with all that is written there.
    fn event(&self, question: &Value) -> Answer {
        let event = question["event"].as_i64().ok_or(Fault::Invalid)?;
        let start = question["start"].as_i64().ok_or(Fault::Invalid)?;
        let (calendars, event) = {
            let reader = hold(&self.reader);
            let reader = reader.as_ref().ok_or(Fault::Storage)?;
            (reader.calendars()?, reader.event(event)?)
        };
        let found = event.and_then(|event| {
            let of = calendars.iter().find(|one| one.id == event.calendar)?;
            calendar::event(of, &event, start, &TimeZone::system())
        });
        Ok(found.unwrap_or(json!({"date":null})))
    }

    fn answer(&self, question: &Value) -> Answer {
        let mut reader = hold(&self.reader);
        let reader = reader.as_mut().ok_or(Fault::Storage)?;
        // Read first, so a change during the answer is reported later.
        let revision = self.revision.load(Ordering::SeqCst);
        Ok(match question["ask"].as_str() {
            Some("mailboxes") => {
                let accounts = reader.senders()?.into_iter();
                let accounts = accounts.map(|sender| {
                    json!({"id":sender.account,"address":sender.address,"name":sender.name,
                        "copies":sender.copies})
                });
                let mailboxes = reader.mailboxes()?.into_iter().map(mailbox);
                let (count, last) = reader.refused()?;
                json!({"revision":revision,"accounts":accounts.collect::<Vec<_>>(),
                    "mailboxes":mailboxes.collect::<Vec<_>>(),
                    "refused":{"count":count,"last":last}})
            }
            Some("order") => {
                let mailboxes = numbers(&question["mailboxes"], ROWS)?;
                let (messages, next) = if question["by"].is_null() {
                    let after: Option<Spot> = match &question["after"] {
                        Value::Null => None,
                        after => match numbers(after, 2)?[..] {
                            [time, id] => Some((time, id)),
                            _ => return Err(Fault::Invalid),
                        },
                    };
                    let (spots, next) = reader.order(&mailboxes, after, ORDER)?;
                    let messages: Vec<_> = spots.into_iter().map(|(_, id)| id).collect();
                    (messages, json!(next))
                } else {
                    let from = match &question["after"] {
                        Value::Null => 0,
                        after => match numbers(after, 1)?[..] {
                            [from] => usize::try_from(from).map_err(|_| Fault::Invalid)?,
                            _ => return Err(Fault::Invalid),
                        },
                    };
                    let all = reader.sorted(&mailboxes, key(&question["by"])?)?;
                    // shortcut: a longer list is sorted again for each part. If mail arrives between
                    // two of them, one can be missing or there twice until the window asks again,
                    // which it does at once.
                    let next = (all.len().saturating_sub(from) > ORDER).then(|| [from + ORDER]);
                    let messages: Vec<_> = all.into_iter().skip(from).take(ORDER).collect();
                    (messages, json!(next))
                };
                let mut answer = json!({"revision":revision,"messages":messages,"next":next});
                if question["count"] == true {
                    answer["unread"] = json!(reader.unread(&messages)?);
                }
                answer
            }
            Some("rows") => {
                let rows = reader.rows(&numbers(&question["messages"], ROWS)?)?;
                let attachments = question["attachments"] == true;
                json!({"rows":rows.into_iter().map(|r| row(r,attachments)).collect::<Vec<_>>()})
            }
            Some("text") => {
                let message = question["message"].as_i64().ok_or(Fault::Invalid)?;
                reader.text(message)?.map_or(json!({"text":null}), shown)
            }
            Some("html") => {
                let message = question["message"].as_i64().ok_or(Fault::Invalid)?;
                let html = match question["pictures"] == true {
                    true => numbered(reader, message)?.map(|(html, _)| html),
                    false => reader.html(message)?,
                };
                json!({"html":html})
            }
            Some("reply") => {
                let message = question["message"].as_i64().ok_or(Fault::Invalid)?;
                let to = match question["to"].as_str() {
                    Some("sender") => To::Sender,
                    Some("all") => To::All,
                    Some("forward") => To::Forward,
                    _ => return Err(Fault::Invalid),
                };
                let row = reader.rows(&[message])?.pop();
                let (Some(row), Some(shown)) = (row, reader.text(message)?) else {
                    return Ok(json!({"typed":null}));
                };
                let origin = reader.origin(message)?;
                let senders = reader.senders()?;
                let typed = writing::answer(&row, &shown, origin.as_ref(), &senders, to);
                json!({"typed":draft(typed),"known":origin.is_some()})
            }
            Some("drafts") => {
                let drafts = reader.drafts()?.into_iter().map(heading);
                json!({"revision":revision,"drafts":drafts.collect::<Vec<_>>()})
            }
            Some("draft") => {
                let draft = question["draft"].as_i64().ok_or(Fault::Invalid)?;
                reader.draft(draft)?.map_or(json!({"draft":null}), saved)
            }
            Some("outbox") => {
                let outbox = reader.departing()?.into_iter().map(departing);
                json!({"revision":revision,"outbox":outbox.collect::<Vec<_>>()})
            }
            _ => return Err(Fault::Invalid),
        })
    }
}

/// The HTML of a message with numbers for its pictures, and their addresses. A message in the
/// folder for spam has none, or its sender would learn that somebody reads it.
fn numbered(
    reader: &Reader,
    message: i64,
) -> aether_storage::Result<Option<(String, Vec<String>)>> {
    let junk = reader.junk(message)?;
    let html = reader.html(message)?;
    Ok(html.map(|html| match junk {
        true => (html, Vec::new()),
        false => pictures::number(&html),
    }))
}

enum Unsent {
    Unfit(Unfit),
    Storage(Error),
}

impl From<Unfit> for Unsent {
    fn from(unfit: Unfit) -> Self {
        Self::Unfit(unfit)
    }
}

impl From<Error> for Unsent {
    fn from(error: Error) -> Self {
        Self::Storage(error)
    }
}

/// Returns the draft's account, or `None` if the draft is not at this revision any more. Runs on
/// the storage thread, so nothing can change in between.
fn send_draft(
    store: &mut Store,
    draft: i64,
    revision: i64,
    nonce: [u8; 16],
) -> Result<Option<u64>, Unsent> {
    let saved = store.draft(draft)?.filter(|s| s.revision == revision);
    let Some(saved) = saved else {
        return Ok(None);
    };
    let account = saved.draft.account;
    let sender = store.senders()?.into_iter().find(|s| s.account == account);
    let sender = sender.ok_or(Unfit::Other)?;
    let now = since_1970();
    let content = |file| Ok::<_, Unsent>(store.file(file)?);
    let letter = writing::build(&saved, &sender, now, nonce, content)?;
    let recipients: Vec<_> = letter.recipients.iter().map(String::as_str).collect();
    let out = Outgoing {
        id: nonce,
        sender: &letter.sender,
        recipients: &recipients,
        message: &letter.message,
    };
    let copy = sender.copies == Some(true);
    let sent = store.send_draft((draft, revision), &out, copy, (now + HOLD).as_secs());
    match sent {
        Ok(sent) => Ok(sent.then_some(account)),
        // The addresses were checked, so only a size is left.
        Err(Error::InvalidInput) => Err(Unfit::TooLarge.into()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::tests::{PASS, profile};
    use aether_storage::{Change, Envelope, Marks, Page, Place, Store};

    struct Peer(UnixStream);

    impl Peer {
        fn new(desk: &Arc<Desk>) -> Self {
            let (peer, socket) = UnixStream::pair().unwrap();
            peer.set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            desk.admit(socket).unwrap();
            Self(peer)
        }

        fn ask(&self, question: &Value) {
            send(&self.0, question).unwrap();
        }

        /// `None` once the connection is closed.
        fn hear(&mut self) -> Option<Value> {
            let mut length = [0; 4];
            match self.0.read_exact(&mut length) {
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return None,
                read => read.unwrap(),
            }
            let mut answer = vec![0; u32::from_be_bytes(length) as usize];
            self.0.read_exact(&mut answer).unwrap();
            Some(serde_json::from_slice(&answer).unwrap())
        }

        fn get(&mut self, question: Value) -> Value {
            self.ask(&question);
            self.hear().unwrap()
        }
    }

    fn desk() -> (tempfile::TempDir, thread::JoinHandle<()>, Arc<Desk>) {
        let (tmp, dir, _) = profile();
        let (mut store, reader) = Store::unlock_for_reading(&dir, PASS).unwrap();
        let scope = store.bind(7, "INBOX").unwrap();
        let base = store.checkpoint(scope).unwrap();
        let envelope = |received| Envelope {
            sender: "Jürgen <j@example.test>".into(),
            subject: "Größe \"1\"".into(),
            received,
        };
        let marks = Marks {
            flags: ["$seen".to_owned()].into(),
            ..Marks::default()
        };
        let (old, new) = (envelope(100), envelope(200));
        let put = |id, envelope| Change::Put {
            id,
            body: "line\nline",
            envelope,
            marks: &marks,
        };
        let puts = [put("1", &old), put("2", &new)];
        store
            .apply(&base, Page::Complete("s".into()), &puts)
            .unwrap();
        let (events, mut rx) = mpsc::channel(8);
        let desk = Arc::new(Desk::new(reader, events));
        // Stands in for the storage thread.
        let writer = thread::spawn(move || {
            while let Some(Event::Store(job) | Event::Quiet(job)) = rx.blocking_recv() {
                job(&mut store);
            }
        });
        (tmp, writer, desk)
    }

    #[test]
    fn lists_are_sorted_by_what_they_show() {
        let envelope = Envelope {
            sender: "\"Zoë\" <a@example.test>".into(),
            subject: "Re: AW: re : Plan: B".into(),
            received: 1,
        };
        let read = BTreeSet::from([SEEN.to_owned()]);
        let by = |by: &str, flags| key(&json!(by)).ok().unwrap()(&envelope, flags);
        assert_eq!(by("sender", &read), "zoë");
        assert_eq!(by("subject", &read), "plan: b");
        assert!(by("unread", &BTreeSet::new()) < by("unread", &read));
    }

    #[test]
    fn questions_are_answered_and_nonsense_is_refused() {
        let (_tmp, _store, desk) = desk();
        let mut peer = Peer::new(&desk);
        let shown = peer.get(json!({"ask":"mailboxes"}));
        let mailbox = shown["mailboxes"][0]["id"].clone();
        let expected = json!({"revision":0,"accounts":[],
            "mailboxes":[{"id":mailbox,"account":7,"name":"","role":null}],
            "refused":{"count":0,"last":0}});
        assert_eq!(shown, expected);
        let order = peer.get(json!({"ask":"order","mailboxes":[mailbox]}));
        assert_eq!(order["next"], json!(null));
        let [new, old] = &order["messages"].as_array().unwrap()[..] else {
            panic!("{order}");
        };
        let rest = json!({"ask":"order","mailboxes":[mailbox],"after":[200,new]});
        assert_eq!(peer.get(rest)["messages"], json!([old]));
        let mut by_sender = json!({"ask":"order","mailboxes":[mailbox],"by":"sender"});
        let sorted = json!({"revision":0,"messages":[new, old],"next":null});
        assert_eq!(peer.get(by_sender.clone()), sorted);
        by_sender["after"] = json!([1]);
        assert_eq!(peer.get(by_sender)["messages"], json!([old]));
        let rows = peer.get(json!({"ask":"rows","messages":[old, 999]}));
        let row = json!({"id":old,"account":7,"folder":1,"remote":"1",
            "sender":"Jürgen <j@example.test>","subject":"Größe \"1\"","received":100,
            "flags":["$seen"]});
        assert_eq!(rows, json!({"rows":[row]}));
        let rows = peer.get(json!({"ask":"rows","messages":[old],"attachments":true}));
        assert_eq!(rows["rows"][0]["attached"], false);
        let count =
            peer.get(json!({"ask":"order","mailboxes":[mailbox],"after":[200,new],"count":true}));
        assert_eq!(count["unread"], 0);
        let text = peer.get(json!({"ask":"text","message":new}));
        let expected = json!({"text":"line\nline","state":"waiting","html":false,
            "attachments":[]});
        assert_eq!(text, expected);
        // Without a task for the account nobody fetches it.
        let fetch = json!({"ask":"fetch","account":7,"folder":1,"remote":"2"});
        assert_eq!(peer.get(fetch.clone()), json!({}));
        let wishes = desk.wishes(7);
        assert_eq!(wishes.take_opened(), None);
        assert_eq!(peer.get(fetch), json!({}));
        let scope = Scope { account: 7, id: 1 };
        assert_eq!(wishes.take_opened(), Some((scope, "2".into())));
        assert!(!wishes.take_change());
        let gone = peer.get(json!({"ask":"text","message":999}));
        assert_eq!(gone, json!({"text":null}));

        let mut html = |id: &Value| peer.get(json!({"ask":"html","message":id}));
        assert_eq!(html(new), json!({"html":null}));
        let text = aether_storage::Text {
            body: "b".into(),
            html: Some("<p>\"b\"".into()),
            ..Default::default()
        };
        let keep = move |store: &mut Store| {
            store.keep_text(scope, "2", Some(&text), Duration::from_secs(300), true)
        };
        assert!(matches!(desk.store(keep), Ok(true)));
        assert_eq!(html(new), json!({"html":"<p>\"b\""}));
        let text = aether_storage::Text {
            body: "b".into(),
            html: Some("<img src=https://a.test/1><p>\"b\"".into()),
            ..Default::default()
        };
        let keep = move |store: &mut Store| {
            store.keep_text(scope, "2", Some(&text), Duration::from_secs(300), true)
        };
        assert!(matches!(desk.store(keep), Ok(true)));
        // A window from before asks without this.
        assert_eq!(
            html(new),
            json!({"html":"<img src=https://a.test/1><p>\"b\""})
        );
        let numbered = peer.get(json!({"ask":"html","message":new,"pictures":true}));
        assert_eq!(
            numbered,
            json!({"html":"<img src=aether-picture:0><p>\"b\""})
        );
        let address = |number: u64| {
            let question = json!({"ask":"picture","message":new,"number":number});
            desk.address(&question).ok()
        };
        assert_eq!(address(0).as_deref(), Some("https://a.test/1"));
        assert_eq!(address(1), None);
        let none = json!({"ask":"picture","message":new,"number":1});
        assert_eq!(peer.get(none), json!({"error":GONE}));
        let text = peer.get(json!({"ask":"text","message":new}));
        assert_eq!((&text["text"], &text["html"]), (&json!("b"), &json!(true)));

        for nonsense in [
            json!(null),
            json!([]),
            json!({"ask":"everything"}),
            json!({"ask":"order"}),
            json!({"ask":"order","mailboxes":["1"]}),
            json!({"ask":"order","mailboxes":(0..101).collect::<Vec<_>>()}),
            json!({"ask":"order","mailboxes":[1],"after":[1]}),
            json!({"ask":"order","mailboxes":[1],"by":"size"}),
            json!({"ask":"order","mailboxes":[1],"by":"sender","after":[-1]}),
            json!({"ask":"rows","messages":vec![1; ROWS + 1]}),
            json!({"ask":"rows","messages":[1.5]}),
            json!({"ask":"text"}),
            json!({"ask":"html"}),
            json!({"ask":"picture","message":1}),
            json!({"ask":"picture","number":1}),
            json!({"ask":"fetch","account":7}),
            json!({"ask":"files","account":7}),
            json!({"ask":"piece","account":7,"folder":1,"remote":"2","part":"x"}),
            json!({"ask":"piece","account":7,"folder":1,"remote":"2","part":1,"from":0}),
            json!({"ask":"change","since":-1}),
            json!({"ask":"flag"}),
            wish("$deleted", json!(true)),
            wish("$seen $flagged", json!(true)),
            wish("$seen", json!(1)),
            json!({"ask":"dismiss"}),
            relocation("sent"),
            relocation("nowhere"),
            json!({"ask":"destroy","account":7,"folder":1}),
            json!({"ask":"move","to":"trash"}),
            json!({"ask":"undo","account":7,"folder":1}),
        ] {
            assert_eq!(peer.get(nonsense), json!({"error":"invalid"}));
        }
        peer.0.write_all(&[0, 0, 0, 1, b'{']).unwrap();
        assert_eq!(peer.hear(), Some(json!({"error":"invalid"})));
        // Too long to read, so nothing after it can be trusted.
        peer.0.write_all(&[0, 128, 0, 1]).unwrap();
        assert_eq!(peer.hear(), None);
    }

    /// Asks for a flag of the older message.
    fn wish(flag: &str, on: Value) -> Value {
        json!({"ask":"flag","account":7,"folder":1,"remote":"1","flag":flag,"on":on})
    }

    #[test]
    fn a_change_is_stored_shown_and_wakes_its_account() {
        let (_tmp, _writer, desk) = desk();
        let mut peer = Peer::new(&desk);
        let woken = |account| desk.wishes(account).take_change();
        let mailbox = peer.get(json!({"ask":"mailboxes"}))["mailboxes"][0]["id"].clone();
        let order = peer.get(json!({"ask":"order","mailboxes":[mailbox]}));
        let old = order["messages"][1].clone();
        assert!(!woken(7) && !woken(8));
        for (flag, on, shown) in [
            (STARRED, true, json!([STARRED, SEEN])),
            (SEEN, false, json!([STARRED])),
            (STARRED, false, json!([])),
        ] {
            assert_eq!(peer.get(wish(flag, json!(on))), json!({"stored":true}));
            let rows = peer.get(json!({"ask":"rows","messages":[old]}));
            assert_eq!(rows["rows"][0]["flags"], shown);
            assert!(woken(7) && !woken(8));
        }
        let mut gone = wish(SEEN, json!(true));
        gone["remote"] = json!("3");
        assert_eq!(peer.get(gone), json!({"stored":false}));
        assert!(!woken(7));

        let give_up = |store: &mut Store| {
            let scope = store.bind(7, "INBOX")?;
            let id = store.claim(scope)?.unwrap().id;
            store.refuse(scope, id, aether_storage::Refusal::Forbidden)
        };
        desk.store(give_up).ok().unwrap();
        let refused = peer.get(json!({"ask":"mailboxes"}))["refused"].clone();
        assert_eq!(refused["count"], 1);
        let last = &refused["last"];
        assert_eq!(peer.get(json!({"ask":"dismiss","last":last})), json!({}));
        let refused = peer.get(json!({"ask":"mailboxes"}))["refused"].clone();
        assert_eq!(refused["count"], 0);
    }

    /// Asks for the files of the newer message, or for a piece of one.
    fn about_files(part: Option<&str>) -> Value {
        match part {
            None => json!({"ask":"files","account":7,"folder":1,"remote":"2"}),
            Some(part) => json!({"ask":"piece","account":7,"folder":1,"remote":"2",
                "part":part,"from":5}),
        }
    }

    /// The next question for the account's task.
    fn wanted(wishes: &Wishes) -> Want {
        loop {
            match wishes.take_wanted() {
                Some(want) => return want,
                None => thread::sleep(Duration::from_millis(1)),
            }
        }
    }

    #[test]
    fn files_are_handed_over_from_the_account_s_task() {
        let (_tmp, _store, desk) = desk();
        let mut peer = Peer::new(&desk);
        let unreachable = json!({"error":"unreachable"});
        assert_eq!(peer.get(about_files(None)), unreachable);
        let wishes = desk.wishes(7);
        // The task has no time for it.
        let asked = Instant::now();
        assert_eq!(peer.get(about_files(None)), unreachable);
        assert!(asked.elapsed() >= PATIENCE);
        assert!(wishes.take_wanted().is_none());

        peer.ask(&about_files(None));
        let want = wanted(&wishes);
        assert_eq!((want.scope, &*want.id), (Scope { account: 7, id: 1 }, "2"));
        assert_eq!(want.piece, None);
        // Slower than the time to find someone who answers.
        thread::sleep(PATIENCE + Duration::from_millis(100));
        let sample = || File {
            attachment: Attachment {
                name: "a".into(),
                kind: "b/c".into(),
                size: None,
            },
            cid: Some("image@example.test".into()),
            part: "none 2".into(),
            most: 9,
        };
        want.answer
            .send(Ok(Some(Found::Files(vec![sample()]))))
            .unwrap();
        drop(want.bell);
        let file = json!({"name":"a","kind":"b/c","size":null,"part":"none 2","most":9});
        assert_eq!(peer.hear(), Some(json!({"files":[file]})));

        let mut inline = about_files(None);
        inline["inline"] = json!(true);
        peer.ask(&inline);
        let want = wanted(&wishes);
        want.answer
            .send(Ok(Some(Found::Files(vec![sample()]))))
            .unwrap();
        drop(want.bell);
        let mut file = file;
        file["cid"] = json!("image@example.test");
        assert_eq!(peer.hear(), Some(json!({"files":[file],"inline":true})));

        peer.ask(&about_files(Some("none 2")));
        let want = wanted(&wishes);
        assert_eq!(want.piece, Some(("none 2".into(), 5)));
        let piece = Piece {
            bytes: b"\"\0\xff".into(),
            next: Some(8),
            damaged: true,
        };
        want.answer.send(Ok(Some(Found::Piece(piece)))).unwrap();
        drop(want.bell);
        assert_eq!(peer.hear(), Some(json!({"next":8,"damaged":true})));
        let mut content = [0; 7];
        peer.0.read_exact(&mut content).unwrap();
        assert_eq!(content, *b"\0\0\0\x03\"\0\xff");

        for (given, expected) in [
            (Ok(None), "gone"),
            (Err(Failure::Expired), "gone"),
            (Err(Failure::Protocol), "protocol"),
            (Err(Failure::Interrupted), "interrupted"),
            (Err(Failure::LoginRefused), "unreachable"),
        ] {
            peer.ask(&about_files(Some("x")));
            let want = wanted(&wishes);
            want.answer.send(given).unwrap();
            drop(want.bell);
            assert_eq!(peer.hear(), Some(json!({"error":expected})));
        }
        // The task ends in the middle of it.
        peer.ask(&about_files(None));
        drop(wanted(&wishes));
        assert_eq!(peer.hear(), Some(unreachable));

        // Nobody waits any more, so the server is not asked.
        peer.ask(&about_files(None));
        let want = wanted(&wishes);
        drop(peer);
        while !want.answer.is_closed() {
            thread::sleep(Duration::from_millis(1));
        }
        // A lock ends the wait at once.
        let mut peer = Peer::new(&desk);
        peer.ask(&about_files(None));
        let want = wanted(&wishes);
        desk.close();
        assert_eq!(peer.hear(), None);
        while !want.answer.is_closed() {
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Asks to move the older message.
    fn relocation(to: &str) -> Value {
        json!({"ask":"move","account":7,"folder":1,"remote":"1","to":to})
    }

    #[test]
    fn a_move_hides_the_message_and_can_be_taken_back() {
        let (_tmp, _writer, desk) = desk();
        let mut peer = Peer::new(&desk);
        let woken = || desk.wishes(7).take_change();
        let mailbox = peer.get(json!({"ask":"mailboxes"}))["mailboxes"][0]["id"].clone();
        let order = json!({"ask":"order","mailboxes":[mailbox]});
        let all = peer.get(order.clone())["messages"].clone();
        assert!(!woken());
        let none = json!({"stored":false,"folders":0});
        assert_eq!(peer.get(relocation("trash")), none);
        assert!(!woken());
        assert_eq!(peer.get(relocation("archive")), json!({"stored":true}));
        assert!(woken());
        assert_eq!(peer.get(order.clone())["messages"], json!([all[0]]));
        let state = desk.store(|store| {
            let scope = store.bind(7, "INBOX")?;
            Ok(store.outstanding(scope)?.unwrap().1)
        });
        let Ok(aether_storage::OperationState::Held(until)) = state else {
            panic!("it is not held");
        };
        let left = until.saturating_sub(since_1970());
        assert!((HOLD / 2..=HOLD).contains(&left), "{left:?}");
        let undo = json!({"ask":"undo","account":7,"folder":1,"remote":"1"});
        assert_eq!(peer.get(undo.clone()), json!({"undone":true}));
        assert_eq!(peer.get(undo), json!({"undone":false}));
        assert_eq!(peer.get(order)["messages"], all);
        // It is in the inbox, so it cannot be deleted for good.
        let mut destroy = relocation("archive");
        destroy["ask"] = json!("destroy");
        assert_eq!(peer.get(destroy.clone()), json!({"stored":false}));
        let named = desk.store(|store| {
            let scope = store.bind(7, "INBOX")?;
            let trash = Place {
                remote: String::new(),
                name: "Trash".into(),
                role: Some("trash".into()),
            };
            store.describe(scope, &[trash])
        });
        assert!(named.is_ok());
        assert_eq!(peer.get(destroy), json!({"stored":true}));
        assert!(woken());
        let mut gone = relocation("archive");
        gone["remote"] = json!("3");
        assert_eq!(peer.get(gone), json!({"stored":false}));
    }

    fn typed(account: &Value, to: &str) -> Value {
        json!({"account":account,"to":to,"cc":"","bcc":"","subject":"Hi","body":"text\0\n",
            "answers":"","references":""})
    }

    /// The desk with an account that sends over SMTP, and its number.
    fn sender(desk: &Desk) -> Value {
        let server = |host: &str| aether_storage::Server {
            host: host.into(),
            port: 1,
            starttls: false,
            user: "me".into(),
        };
        let account = aether_storage::Account {
            address: "me@example.test".into(),
            secret: "synthetic".to_owned().into(),
            token: false,
            servers: aether_storage::Servers::Imap {
                imap: server("imap.example.test"),
                smtp: server("smtp.example.test"),
            },
        };
        let added = desk.store(move |store| store.add_account(&account));
        json!(added.ok().unwrap())
    }

    #[test]
    fn a_draft_is_kept_sent_and_taken_back() {
        let (_tmp, _writer, desk) = desk();
        let account = sender(&desk);
        let mut peer = Peer::new(&desk);
        let known = peer.get(json!({"ask":"mailboxes"}))["accounts"][0].clone();
        assert_eq!(
            (&known["name"], &known["copies"]),
            (&json!(""), &json!(true))
        );
        let named = json!({"ask":"sender","account":account,"name":"Zoë","copies":false});
        assert_eq!(peer.get(named), json!({"stored":true}));
        let known = peer.get(json!({"ask":"mailboxes"}))["accounts"][0].clone();
        assert_eq!(
            (&known["name"], &known["copies"]),
            (&json!("Zoë"), &json!(false))
        );
        let nobody = json!({"ask":"sender","account":99,"name":null,"copies":null});
        assert_eq!(peer.get(nobody), json!({"stored":false}));

        let save = |over: &Value, typed: Value| json!({"ask":"save","draft":over["draft"],"revision":over["revision"],"typed":typed});
        let mut kept = peer.get(save(&json!({}), typed(&account, "bob")));
        let (draft, first) = (kept["draft"].clone(), kept.clone());
        let mut send = |kept: &Value| {
            peer.get(json!({"ask":"send","draft":kept["draft"],"revision":kept["revision"]}))
        };
        let wrong = json!({"sent":false,"why":"address","address":"bob"});
        assert_eq!(send(&kept), wrong);
        kept = peer.get(save(&kept, typed(&account, "a@b.test, A@b.test")));
        assert_eq!(kept["draft"], draft);
        // Another window has the older one, whose text must not be lost.
        let other = peer.get(save(&first, typed(&account, "")));
        assert_ne!(other["draft"], draft);
        let mut send = |kept: &Value| {
            peer.get(json!({"ask":"send","draft":kept["draft"],"revision":kept["revision"]}))
        };
        assert_eq!(send(&first), json!({"sent":false}));
        assert_eq!(send(&other), json!({"sent":false,"why":"nobody"}));

        // A file arrives in pieces.
        let attach = json!({"ask":"attach","draft":draft,"name":"a.txt","kind":"text/plain",
            "size":5});
        let file = peer.get(attach.clone())["file"].clone();
        let mut fill = |from: u64, content: &[u8]| {
            peer.ask(&json!({"ask":"fill","file":file,"from":from}));
            send_bytes(&peer.0, content).unwrap();
            peer.hear().unwrap()
        };
        assert_eq!(fill(0, b"\0\xff\n"), json!({"next":3}));
        assert_eq!(fill(0, b"x"), json!({"error":"invalid"}));
        let unfinished = json!({"ask":"send","draft":draft,"revision":kept["revision"]});
        assert_eq!(
            peer.get(unfinished.clone()),
            json!({"sent":false,"why":"file"})
        );
        peer.ask(&json!({"ask":"fill","file":file,"from":3}));
        send_bytes(&peer.0, b"ab").unwrap();
        assert_eq!(peer.hear(), Some(json!({"next":5})));
        let mut huge = attach;
        huge["size"] = json!(1_u64 << 40);
        assert_eq!(peer.get(huge), json!({"error":"too-large"}));
        let saved = peer.get(json!({"ask":"draft","draft":draft}));
        assert_eq!(saved["files"][0]["whole"], true);
        assert_eq!(saved["draft"]["to"], "a@b.test, A@b.test");
        assert_eq!(saved["draft"]["body"], "text\0\n");
        let mut long = typed(&account, "");
        long["body"] = json!("x".repeat(aether_storage::MAX_BODY + 1));
        assert_eq!(
            peer.get(save(&json!({}), long)),
            json!({"error":"too-large"})
        );

        // It is in the outbox, and its account's task knows.
        let wishes = desk.wishes(account.as_u64().unwrap());
        assert!(!wishes.take_change());
        assert_eq!(peer.get(unfinished.clone()), json!({"sent":true}));
        assert!(wishes.take_change());
        assert_eq!(peer.get(unfinished), json!({"sent":false}));
        let outbox = peer.get(json!({"ask":"outbox"}))["outbox"].clone();
        assert_eq!(outbox.as_array().unwrap().len(), 1);
        assert_eq!(
            (&outbox[0]["id"], &outbox[0]["untouched"]),
            (&draft, &json!(true))
        );
        let recipients = outbox[0]["recipients"].as_array().unwrap();
        assert_eq!(recipients.len(), 1);
        assert_eq!(
            (&recipients[0]["address"], &recipients[0]["state"]),
            (&json!("a@b.test"), &json!("queued"))
        );
        let left = recipients[0]["due"].as_u64().unwrap() - since_1970().as_secs();
        assert!((5..=10).contains(&left), "{left}");
        let drafts = peer.get(json!({"ask":"drafts"}))["drafts"].clone();
        assert_eq!(drafts.as_array().unwrap().len(), 1);
        assert_eq!(drafts[0]["id"], other["draft"]);

        let recall = json!({"ask":"recall","draft":draft});
        assert_eq!(peer.get(recall.clone()), json!({"undone":true}));
        assert_eq!(peer.get(recall), json!({"undone":false}));
        assert_eq!(peer.get(json!({"ask":"outbox"}))["outbox"], json!([]));
        let discard = |on: bool| json!({"ask":"discard","draft":draft,"on":on});
        assert_eq!(peer.get(discard(true)), json!({"done":true}));
        assert_eq!(peer.get(discard(false)), json!({"done":true}));
        assert_eq!(
            peer.get(json!({"ask":"detach","file":file})),
            json!({"done":true})
        );
        let saved = peer.get(json!({"ask":"draft","draft":draft}));
        assert_eq!(saved["files"], json!([]));
        assert_eq!(
            peer.get(json!({"ask":"draft","draft":999})),
            json!({"draft":null})
        );
        let nothing = json!({"ask":"decide","draft":draft,"how":"again"});
        assert_eq!(peer.get(nothing), json!({"done":false}));

        for nonsense in [
            json!({"ask":"save"}),
            save(&json!({"draft":1}), typed(&account, "")),
            save(&json!({}), typed(&json!("1"), "")),
            save(&json!({}), json!({"account":1})),
            json!({"ask":"attach","draft":draft,"name":"a","kind":"b"}),
            json!({"ask":"detach"}),
            json!({"ask":"discard","draft":draft}),
            json!({"ask":"send","draft":draft}),
            json!({"ask":"recall"}),
            json!({"ask":"decide","draft":draft,"how":"maybe"}),
            json!({"ask":"sender","account":account,"name":1,"copies":null}),
            json!({"ask":"sender","account":account,"name":"a\nb","copies":null}),
            json!({"ask":"draft"}),
            json!({"ask":"reply","message":1}),
        ] {
            assert_eq!(
                peer.get(nonsense.clone()),
                json!({"error":"invalid"}),
                "{nonsense}"
            );
        }
    }

    #[test]
    fn a_reply_begins_with_what_is_known() {
        let (_tmp, _writer, desk) = desk();
        let mut peer = Peer::new(&desk);
        let mailbox = peer.get(json!({"ask":"mailboxes"}))["mailboxes"][0]["id"].clone();
        let order = peer.get(json!({"ask":"order","mailboxes":[mailbox]}));
        let reply = json!({"ask":"reply","message":order["messages"][0],"to":"sender"});
        let begun = peer.get(reply.clone());
        assert_eq!(begun["known"], false);
        assert_eq!(begun["typed"]["to"], "Jürgen <j@example.test>");
        assert_eq!(begun["typed"]["subject"], "Re: Größe \"1\"");
        // Its text was not fetched yet, and what the list has is no text.
        assert_eq!(begun["typed"]["body"], "");
        let text = aether_storage::Text {
            body: "b".into(),
            origin: aether_storage::Origin {
                id: "1@b.test".into(),
                author: "list@b.test".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let scope = Scope { account: 7, id: 1 };
        let keep = move |store: &mut Store| {
            store.keep_text(scope, "2", Some(&text), Duration::from_secs(300), true)
        };
        assert!(matches!(desk.store(keep), Ok(true)));
        let begun = peer.get(reply);
        assert_eq!(begun["known"], true);
        let typed = &begun["typed"];
        assert_eq!(
            (&typed["to"], &typed["answers"]),
            (&json!("list@b.test"), &json!("1@b.test"))
        );
        assert!(typed["body"].as_str().unwrap().ends_with("wrote:\n> b\n"));
        let gone = json!({"ask":"reply","message":999,"to":"all"});
        assert_eq!(peer.get(gone), json!({"typed":null}));
    }

    #[test]
    fn a_change_is_told_once_and_not_too_often() {
        let (_tmp, _store, desk) = desk();
        let mut peer = Peer::new(&desk);
        let since = |n: u64| json!({"ask":"change","since":n});
        peer.ask(&since(0));
        thread::sleep(Duration::from_millis(100));
        let start = Instant::now();
        desk.notify();
        assert_eq!(peer.hear(), Some(json!({"revision":1})));
        assert!(start.elapsed() < PACE);
        // Many changes become one answer.
        peer.ask(&since(1));
        for _ in 0..1000 {
            desk.notify();
        }
        assert_eq!(peer.hear(), Some(json!({"revision":1001})));
        assert!(start.elapsed() >= PACE);
        // One from an earlier unlock counts as different.
        assert_eq!(peer.get(since(5000)), json!({"revision":1001}));
        // Bytes left over from earlier changes are no change.
        peer.ask(&since(1001));
        let short = Some(Duration::from_millis(700));
        peer.0.set_read_timeout(short).unwrap();
        let quiet = peer.0.read(&mut [0]).unwrap_err().kind();
        assert_eq!(quiet, io::ErrorKind::WouldBlock);
    }

    #[test]
    fn a_client_that_leaves_makes_room() {
        let (_tmp, _store, desk) = desk();
        let mut peers: Vec<_> = (0..CLIENTS).map(|_| Peer::new(&desk)).collect();
        assert_eq!(Peer::new(&desk).hear(), Some(json!({"error":"busy"})));
        // Also while it waits for a change that does not come.
        peers[0].ask(&json!({"ask":"change","since":0}));
        thread::sleep(Duration::from_millis(50));
        peers.remove(0);
        let until = Instant::now() + Duration::from_secs(5);
        while hold(&desk.clients).as_ref().unwrap().len() == CLIENTS {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(5));
        }
        let again = Peer::new(&desk).get(json!({"ask":"mailboxes"}));
        assert_eq!(again["revision"], 0);
    }

    #[test]
    fn closing_ends_every_connection_and_the_reader() {
        let (_tmp, writer, desk) = desk();
        let [mut idle, mut waiting, mut asking] = [0; 3].map(|_| Peer::new(&desk));
        waiting.ask(&json!({"ask":"change","since":0}));
        let busy = thread::spawn(move || {
            let questions = [json!({"ask":"mailboxes"}), wish(STARRED, json!(true))];
            let mut questions = questions.iter().cycle();
            while send(&asking.0, questions.next().unwrap()).is_ok() && asking.hear().is_some() {}
        });
        thread::sleep(Duration::from_millis(100));
        let start = Instant::now();
        desk.close();
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(hold(&desk.reader).is_none());
        assert_eq!(idle.hear(), None);
        assert_eq!(waiting.hear(), None);
        busy.join().unwrap();
        assert_eq!(Peer::new(&desk).hear(), Some(json!({"error":"locked"})));
        // Nothing holds the profile any more.
        drop(desk);
        writer.join().unwrap();
    }
}
