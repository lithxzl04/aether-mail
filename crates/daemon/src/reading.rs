//! Answers questions about mail on mail.sock, from a second connection to the profile (ADR-0018),
//! and queues changes of two flags (ADR-0019) and moves to the archive or the trash (ADR-0020), and
//! from there back to the inbox or away for good (ADR-0021).
//! Any program of the user may ask while Aether is unlocked. A lock closes all of it.
//!
//! Both directions carry JSON with its length in front, as four big-endian bytes. A connection
//! has one question and one answer at a time.
use crate::{
    hold,
    mailbox::{HOLD, Job, Wishes},
    outbox::since_1970,
    session::Event,
};
use aether_core::Scope;
use aether_ipc::{SEEN, STARRED, invalid, receive, send};
use aether_storage::{
    Asked, Attachment, Error, Goal, Interrupter, Listed, Move, Mutation, Reader, Row, Shown, Spot,
    State, Store,
};
use rustix::{
    event::{PollFd, PollFlags, poll},
    io::Errno,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc as std_mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

const CLIENTS: usize = 4;
const QUESTION: usize = 64 * 1024;
/// Messages in one answer about an order, and in one question for rows.
const ORDER: usize = 65_536;
const ROWS: usize = 200;
/// Shortest time between two answers that say something changed. A first sync commits many pages
/// a second.
const PACE: Duration = Duration::from_millis(500);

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
}

struct Client {
    socket: UnixStream,
    /// A byte here wakes a client that waits for a change.
    wake: UnixStream,
}

enum Fault {
    Invalid,
    Storage,
}

impl From<Error> for Fault {
    fn from(error: Error) -> Self {
        match error {
            Error::InvalidInput => Self::Invalid,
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

fn mailbox(mailbox: Listed) -> Value {
    let Listed {
        id,
        account,
        name,
        role,
    } = mailbox;
    json!({"id":id,"account":account,"name":name,"role":role})
}

fn row(row: Row) -> Value {
    let Row {
        id,
        account,
        folder,
        remote,
        envelope,
        flags,
    } = row;
    json!({"id":id,"account":account,"folder":folder,"remote":remote,"sender":envelope.sender,
        "subject":envelope.subject,"received":envelope.received,"flags":flags})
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
    let attachments = attachments
        .into_iter()
        .map(|Attachment { name, kind, size }| json!({"name":name,"kind":kind,"size":size}));
    json!({"text":text,"state":state,"html":html,
        "attachments":attachments.collect::<Vec<_>>()})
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
        }
    }

    /// Tells the account's task what the user wants.
    pub fn wishes(&self, account: u64) -> Arc<Wishes> {
        hold(&self.wishes).entry(account).or_default().clone()
    }

    /// Serves a client whose user was checked, on a thread of its own.
    pub fn admit(self: &Arc<Self>, mut socket: UnixStream) -> io::Result<()> {
        let (wake, woken) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        woken.set_nonblocking(true)?;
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
            let _ = desk.talk(&mut socket, &woken);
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

    fn talk(&self, socket: &mut UnixStream, woken: &UnixStream) -> io::Result<()> {
        let mut told = None;
        loop {
            // Whatever is no JSON becomes null, which is no question.
            let question: Value =
                serde_json::from_slice(&receive(socket, QUESTION, None)?).unwrap_or_default();
            let answer = match question["ask"].as_str() {
                Some("change") => match question["since"].as_u64() {
                    Some(since) => Ok(self.change(since, socket, woken, &mut told)?),
                    None => Err(Fault::Invalid),
                },
                Some("fetch") => self.fetch(&question),
                Some("flag") => self.flag(&question),
                Some("move") => self.relocate(&question),
                Some("destroy") => self.destroy(&question),
                Some("undo") => self.take_back(&question),
                Some("dismiss") => self.dismiss(&question),
                _ => self.answer(&question),
            };
            match answer {
                Ok(answer) => send(socket, &answer)?,
                Err(Fault::Invalid) => refuse(socket, "invalid")?,
                Err(Fault::Storage) => refuse(socket, "storage")?,
            }
        }
    }

    /// Returns once the revision is not `since`, or with an error once the client is gone.
    fn change(
        &self,
        since: u64,
        socket: &UnixStream,
        mut woken: &UnixStream,
        told: &mut Option<Instant>,
    ) -> io::Result<Value> {
        while self.revision.load(Ordering::SeqCst) == since {
            let mut waiting = [
                PollFd::new(socket, PollFlags::IN),
                PollFd::new(woken, PollFlags::IN),
            ];
            match poll(&mut waiting, None) {
                Err(Errno::INTR) => continue,
                ready => ready?,
            };
            // Nothing may be sent before the answer, so the client is gone.
            if !waiting[0].revents().is_empty() {
                return Err(invalid());
            }
            let _ = woken.read(&mut [0; 64]);
        }
        if let Some(early) = told.and_then(|told| PACE.checked_sub(told.elapsed())) {
            thread::sleep(early);
        }
        *told = Some(Instant::now());
        Ok(json!({"revision":self.revision.load(Ordering::SeqCst)}))
    }

    /// Runs a step on the storage thread. Once this returns, the step is durable.
    fn store<T: Send + 'static>(
        &self,
        step: impl FnOnce(&mut Store) -> aether_storage::Result<T> + Send + 'static,
    ) -> Result<T, Fault> {
        let (answer, answered) = std_mpsc::sync_channel(1);
        let job: Job = Box::new(move |store| {
            let _ = answer.send(step(store));
        });
        // A lock drops the job unanswered.
        let _ = self.events.blocking_send(Event::Store(job));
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

    fn answer(&self, question: &Value) -> Answer {
        let mut reader = hold(&self.reader);
        let reader = reader.as_mut().ok_or(Fault::Storage)?;
        // Read first, so a change during the answer is reported later.
        let revision = self.revision.load(Ordering::SeqCst);
        Ok(match question["ask"].as_str() {
            Some("mailboxes") => {
                let accounts = reader.accounts()?.into_iter();
                let accounts = accounts.map(|(id, address)| json!({"id":id,"address":address}));
                let mailboxes = reader.mailboxes()?.into_iter().map(mailbox);
                let (count, last) = reader.refused()?;
                json!({"revision":revision,"accounts":accounts.collect::<Vec<_>>(),
                    "mailboxes":mailboxes.collect::<Vec<_>>(),
                    "refused":{"count":count,"last":last}})
            }
            Some("order") => {
                let mailboxes = numbers(&question["mailboxes"], ROWS)?;
                let after: Option<Spot> = match &question["after"] {
                    Value::Null => None,
                    after => match numbers(after, 2)?[..] {
                        [time, id] => Some((time, id)),
                        _ => return Err(Fault::Invalid),
                    },
                };
                let (spots, next) = reader.order(&mailboxes, after, ORDER)?;
                let messages: Vec<_> = spots.into_iter().map(|(_, id)| id).collect();
                json!({"revision":revision,"messages":messages,"next":next})
            }
            Some("rows") => {
                let rows = reader.rows(&numbers(&question["messages"], ROWS)?)?;
                json!({"rows":rows.into_iter().map(row).collect::<Vec<_>>()})
            }
            Some("text") => {
                let message = question["message"].as_i64().ok_or(Fault::Invalid)?;
                reader.text(message)?.map_or(json!({"text":null}), shown)
            }
            Some("html") => {
                let message = question["message"].as_i64().ok_or(Fault::Invalid)?;
                json!({"html":reader.html(message)?})
            }
            _ => return Err(Fault::Invalid),
        })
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
            while let Some(Event::Store(job)) = rx.blocking_recv() {
                job(&mut store);
            }
        });
        (tmp, writer, desk)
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
        let rows = peer.get(json!({"ask":"rows","messages":[old, 999]}));
        let row = json!({"id":old,"account":7,"folder":1,"remote":"1",
            "sender":"Jürgen <j@example.test>","subject":"Größe \"1\"","received":100,
            "flags":["$seen"]});
        assert_eq!(rows, json!({"rows":[row]}));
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
            json!({"ask":"rows","messages":vec![1; ROWS + 1]}),
            json!({"ask":"rows","messages":[1.5]}),
            json!({"ask":"text"}),
            json!({"ask":"html"}),
            json!({"ask":"fetch","account":7}),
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
        peer.0.write_all(&[0, 1, 0, 1]).unwrap();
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
