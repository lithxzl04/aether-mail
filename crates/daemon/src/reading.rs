//! Answers questions about mail on mail.sock, from a second connection to the profile (ADR-0018).
//! Any program of the user may ask while Aether is unlocked. A lock closes all of it.
//!
//! Both directions carry JSON with its length in front, as four big-endian bytes. A connection
//! has one question and one answer at a time.
use crate::{hold, invalid, read_until};
use aether_storage::{Error, Interrupter, Listed, Reader, Row, Spot};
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
    },
    thread,
    time::{Duration, Instant},
};

const CLIENTS: usize = 4;
const QUESTION: usize = 64 * 1024;
/// Messages in one answer about an order, and in one question for rows.
const ORDER: usize = 65_536;
const ROWS: usize = 200;
/// Shortest time between two answers that say something changed. A first sync commits many pages
/// a second.
const PACE: Duration = Duration::from_millis(500);

/// What one unlocked profile lets others read.
pub struct Desk {
    reader: Mutex<Option<Reader>>,
    interrupter: Interrupter,
    /// `None` once it is closed.
    clients: Mutex<Option<BTreeMap<u64, Client>>>,
    /// Differs after every change to the mail. Starts again with every unlock.
    revision: AtomicU64,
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

fn send(mut socket: &UnixStream, answer: &Value) -> io::Result<()> {
    let body = answer.to_string();
    let length = u32::try_from(body.len()).map_err(|_| invalid())?;
    let mut frame = length.to_be_bytes().to_vec();
    frame.extend_from_slice(body.as_bytes());
    socket.write_all(&frame)
}

/// Waits as long as it takes for a question to begin, but not for the rest of it.
fn receive(socket: &mut UnixStream) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    socket.set_read_timeout(None)?;
    socket.read_exact(&mut length[..1])?;
    let deadline = Instant::now() + Duration::from_secs(2);
    read_until(socket, &mut length[1..], deadline)?;
    let length = u32::from_be_bytes(length) as usize;
    if length > QUESTION {
        return Err(invalid());
    }
    let mut question = vec![0; length];
    read_until(socket, &mut question, deadline)?;
    Ok(question)
}

pub fn refuse(socket: &UnixStream, why: &str) -> io::Result<()> {
    send(socket, &json!({"error":why}))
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
        envelope,
        flags,
    } = row;
    json!({"id":id,"account":account,"sender":envelope.sender,"subject":envelope.subject,
        "received":envelope.received,"flags":flags})
}

impl Desk {
    pub fn new(reader: Reader) -> Self {
        Self {
            interrupter: reader.interrupter(),
            reader: Mutex::new(Some(reader)),
            clients: Mutex::new(Some(BTreeMap::new())),
            revision: AtomicU64::new(0),
        }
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
            let question: Value = serde_json::from_slice(&receive(socket)?).unwrap_or_default();
            let answer = match question["ask"].as_str() {
                Some("change") => match question["since"].as_u64() {
                    Some(since) => Ok(self.change(since, socket, woken, &mut told)?),
                    None => Err(Fault::Invalid),
                },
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
                json!({"revision":revision,"accounts":accounts.collect::<Vec<_>>(),
                    "mailboxes":mailboxes.collect::<Vec<_>>()})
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
                json!({"text":reader.text(message)?})
            }
            _ => return Err(Fault::Invalid),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::tests::{PASS, profile};
    use aether_storage::{Change, Envelope, Marks, Page, Store};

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

    fn desk() -> (tempfile::TempDir, Store, Arc<Desk>) {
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
        (tmp, store, Arc::new(Desk::new(reader)))
    }

    #[test]
    fn questions_are_answered_and_nonsense_is_refused() {
        let (_tmp, _store, desk) = desk();
        let mut peer = Peer::new(&desk);
        let shown = peer.get(json!({"ask":"mailboxes"}));
        let mailbox = shown["mailboxes"][0]["id"].clone();
        let expected = json!({"revision":0,"accounts":[],
            "mailboxes":[{"id":mailbox,"account":7,"name":"","role":null}]});
        assert_eq!(shown, expected);
        let order = peer.get(json!({"ask":"order","mailboxes":[mailbox]}));
        assert_eq!(order["next"], json!(null));
        let [new, old] = &order["messages"].as_array().unwrap()[..] else {
            panic!("{order}");
        };
        let rest = json!({"ask":"order","mailboxes":[mailbox],"after":[200,new]});
        assert_eq!(peer.get(rest)["messages"], json!([old]));
        let rows = peer.get(json!({"ask":"rows","messages":[old, 999]}));
        let row = json!({"id":old,"account":7,"sender":"Jürgen <j@example.test>",
            "subject":"Größe \"1\"","received":100,"flags":["$seen"]});
        assert_eq!(rows, json!({"rows":[row]}));
        let text = peer.get(json!({"ask":"text","message":new}));
        assert_eq!(text, json!({"text":"line\nline"}));
        let gone = peer.get(json!({"ask":"text","message":999}));
        assert_eq!(gone, json!({"text":null}));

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
            json!({"ask":"change","since":-1}),
        ] {
            assert_eq!(peer.get(nonsense), json!({"error":"invalid"}));
        }
        peer.0.write_all(&[0, 0, 0, 1, b'{']).unwrap();
        assert_eq!(peer.hear(), Some(json!({"error":"invalid"})));
        // Too long to read, so nothing after it can be trusted.
        peer.0.write_all(&[0, 1, 0, 1]).unwrap();
        assert_eq!(peer.hear(), None);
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
        let (_tmp, store, desk) = desk();
        let [mut idle, mut waiting, mut asking] = [0; 3].map(|_| Peer::new(&desk));
        waiting.ask(&json!({"ask":"change","since":0}));
        let busy = thread::spawn(move || {
            let question = json!({"ask":"mailboxes"});
            while send(&asking.0, &question).is_ok() && asking.hear().is_some() {}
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
        drop(store);
    }
}
