//! One unlocked profile: a storage thread plus a network runtime thread.
//! See ADR-0005 for lock ordering and cancellation.
use crate::{
    mailbox::{self, Job, Mailbox},
    outbox::{self, Outbox, Queue, Transport},
};
use aether_storage::{Account, Error, Interrupter, Store};
use std::{
    collections::BTreeMap,
    io,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc as std_mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use tokio::{
    sync::{
        mpsc::{self, error::TryRecvError},
        oneshot,
    },
    task::JoinSet,
};
use zeroize::Zeroizing;

/// Dead rows removed per turn between events. Rows do not bound the time of a turn, because
/// FTS5 merges and WAL checkpoints land in some turns (T16). Lock interrupts a turn.
const CLEAN_BATCH: usize = 25;

/// Longest a lock waits for network tasks after the store has closed.
pub const LOCK_DEADLINE: Duration = Duration::from_secs(2);

pub enum Event {
    /// What to show for an account in the status.
    State(u64, String),
    /// A sync step. Dropped unanswered on lock.
    Store(Job),
    Status(std_mpsc::SyncSender<String>),
    Lock,
    /// A submission request is waiting in its own channel.
    Wake,
}

fn write_events(
    mut store: Store,
    mut rx: mpsc::Receiver<Event>,
    mut outbox: Queue,
    lock: &AtomicBool,
    mut states: BTreeMap<u64, String>,
) {
    // A crash or an earlier lock can leave dead rows, so clean once after unlock.
    let mut dirty = true;
    while !lock.load(Ordering::Acquire) {
        // Submissions go first, so a final reply waits for at most one sync page.
        if outbox.step(&mut store) {
            // A finished message leaves its bytes to clean up.
            dirty = true;
            continue;
        }
        let event = match rx.try_recv() {
            Ok(event) => event,
            Err(TryRecvError::Empty) if dirty && !lock.load(Ordering::Acquire) => {
                // Any error, including an interrupt, pauses cleanup until the next sync step.
                dirty = store.clean(CLEAN_BATCH).unwrap_or(false);
                continue;
            }
            Err(TryRecvError::Empty) => match rx.blocking_recv() {
                Some(event) => event,
                None => return,
            },
            Err(TryRecvError::Disconnected) => return,
        };
        // Queued work is dropped on lock and refetched after the next unlock.
        if lock.load(Ordering::Acquire) {
            break;
        }
        match event {
            Event::State(account, state) => drop(states.insert(account, state)),
            Event::Store(job) => {
                job(&mut store);
                dirty = true;
            }
            Event::Status(reply) => {
                let accounts: Vec<_> = states
                    .iter()
                    .map(|(account, state)| format!("{account}={state}"))
                    .collect();
                let mut status = format!("unlocked {}", accounts.join(" "));
                for (i, (account, problem)) in outbox.problems.iter().enumerate() {
                    let start = if i == 0 { " outbox=" } else { "," };
                    status += &format!("{start}{account}:{problem}");
                }
                let _ = reply.send(status);
            }
            Event::Wake => {}
            Event::Lock => break,
        }
    }
    outbox.grace(&mut store);
}

/// Network tasks that outlived the lock deadline. The store is already closed.
pub struct Draining(JoinHandle<()>);

impl Draining {
    pub fn is_finished(&self) -> bool {
        self.0.is_finished()
    }
}

pub enum Closed {
    Locked,
    Stuck(Draining),
}

/// Can be used while the session is being locked elsewhere.
pub struct StatusHandle(mpsc::Sender<Event>);

impl StatusHandle {
    pub fn get(&self) -> String {
        let (tx, rx) = std_mpsc::sync_channel(1);
        let _ = self.0.blocking_send(Event::Status(tx));
        rx.recv()
            .unwrap_or_else(|_| "error storage unavailable".into())
    }
}

/// Dropping a session locks it like [`Session::lock`], detaching stuck tasks.
pub struct Session {
    events: mpsc::Sender<Event>,
    lock_requested: Arc<AtomicBool>,
    writer: Option<JoinHandle<()>>,
    interrupter: Option<Interrupter>,
    /// See [`Queue`].
    shield: Arc<Mutex<()>>,
    cancel: Option<oneshot::Sender<()>>,
    network: Option<(JoinHandle<()>, std_mpsc::Receiver<()>)>,
}

impl Session {
    /// Blocks for the passphrase KDF. Call outside any async runtime. `connect` gets the
    /// profile's accounts and returns a transport for each account that sends mail.
    pub fn unlock<M: Mailbox, T: Transport>(
        path: PathBuf,
        pass: Zeroizing<String>,
        mailboxes: Vec<(u64, M)>,
        connect: impl FnOnce(Vec<(u64, Account)>) -> aether_storage::Result<Vec<(u64, T)>>,
    ) -> aether_storage::Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (events, rx) = mpsc::channel(8);
        let (requests, submissions) = std_mpsc::channel();
        let shield = Arc::new(Mutex::new(()));
        let queue = Queue::new(submissions, shield.clone());
        let (ready, opened) = std_mpsc::sync_channel(0);
        let lock_requested = Arc::new(AtomicBool::new(false));
        let flag = lock_requested.clone();
        let starting = |(account, _): &(u64, M)| (*account, "starting".to_owned());
        let states: BTreeMap<_, _> = mailboxes.iter().map(starting).collect();
        if states.len() != mailboxes.len() {
            return Err(Error::InvalidInput);
        }
        let writer = thread::Builder::new()
            .name("storage".into())
            .spawn(move || {
                let result = Store::unlock(&path, &pass);
                drop(pass);
                match result.and_then(|store| Ok((store.accounts()?, store))) {
                    Ok((accounts, store)) => {
                        if ready.send(Ok((store.interrupter(), accounts))).is_ok() {
                            write_events(store, rx, queue, &flag, states);
                        }
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                    }
                }
            })?;
        let mut session = Self {
            events,
            lock_requested,
            writer: Some(writer),
            interrupter: None,
            shield,
            cancel: None,
            network: None,
        };
        let (interrupter, accounts) = opened
            .recv()
            .unwrap_or(Err(Error::Io(io::ErrorKind::Other)))?;
        session.interrupter = Some(interrupter);
        let mut transports = BTreeMap::new();
        for (account, transport) in connect(accounts)? {
            if transports.insert(account, transport).is_some() {
                return Err(Error::InvalidInput);
            }
        }
        // A shared login must never fall through to a separate, unpaused sender.
        if T::SHARED_LOGIN
            && transports
                .keys()
                .any(|id| !mailboxes.iter().any(|(owner, _)| owner == id))
        {
            return Err(Error::InvalidInput);
        }

        let (cancel, cancelled) = oneshot::channel();
        let (done, finished) = std_mpsc::channel();
        let sender = session.events.clone();
        let outbox = Outbox {
            requests,
            events: sender.clone(),
        };
        let network = thread::Builder::new()
            .name("network".into())
            .spawn(move || {
                runtime.block_on(async {
                    let mut tasks = JoinSet::new();
                    for (account, mailbox) in mailboxes {
                        let paired = if T::SHARED_LOGIN {
                            transports
                                .remove(&account)
                                .map(|transport| (transport, outbox.clone()))
                        } else {
                            None
                        };
                        tasks.spawn(mailbox::sync(account, mailbox, sender.clone(), paired));
                    }
                    for (account, transport) in transports {
                        tasks.spawn(outbox::submit(account, transport, outbox.clone()));
                    }
                    let _ = cancelled.await;
                    tasks.shutdown().await;
                });
                // Never wait here for blocking tasks such as DNS lookups.
                runtime.shutdown_background();
                let _ = done.send(());
            })?;
        session.cancel = Some(cancel);
        session.network = Some((network, finished));
        Ok(session)
    }

    pub fn status(&self) -> StatusHandle {
        StatusHandle(self.events.clone())
    }

    pub fn lock(mut self) -> io::Result<Closed> {
        self.close()
    }

    /// The store always closes before this waits on the network. It closes at once, or after
    /// at most the grace period if sent content is waiting for its final reply (ADR-0006).
    fn close(&mut self) -> io::Result<Closed> {
        self.lock_requested.store(true, Ordering::Release);
        // A full queue wakes the writer without this event.
        let _ = self.events.try_send(Event::Lock);
        let stored = match self.writer.take() {
            Some(writer) => {
                // One interrupt can fall between two statements and do nothing.
                if let Some(interrupter) = self.interrupter.take() {
                    while !writer.is_finished() {
                        outbox::interrupt(&interrupter, &self.shield);
                        thread::sleep(Duration::from_millis(5));
                    }
                }
                writer.join().map_err(|_| io::Error::other("worker failed"))
            }
            None => Ok(()),
        };
        drop(self.cancel.take());
        if let Some((network, finished)) = self.network.take() {
            if finished.recv_timeout(LOCK_DEADLINE) == Err(std_mpsc::RecvTimeoutError::Timeout) {
                return Ok(Closed::Stuck(Draining(network)));
            }
            let _ = network.join();
        }
        stored.map(|()| Closed::Locked)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        mailbox::{Batch, Failure, Mutation, Position, Written, synthetic},
        outbox::Request,
        smtp,
    };
    use aether_storage::{Change, Marks, Outgoing, Page, Reply};
    use std::{io::Read, net::TcpListener, time::Instant};
    use tokio::{io::AsyncReadExt, net::TcpStream};

    pub(crate) const PASS: &str = "synthetic session test";

    pub(crate) fn pass() -> Zeroizing<String> {
        Zeroizing::new(PASS.to_owned())
    }

    pub(crate) fn profile() -> (tempfile::TempDir, PathBuf, Zeroizing<String>) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        Store::create(&dir, PASS).unwrap();
        (tmp, dir, pass())
    }

    /// A server that is never past its first answer.
    pub(crate) enum Stuck {
        /// Blocks the runtime thread, like an adapter that ignores cancellation.
        Blocking(Duration),
        Hanging(std::net::SocketAddr),
    }

    impl Mailbox for Stuck {
        async fn folders(&mut self) -> Result<Vec<String>, Failure> {
            match self {
                Self::Blocking(time) => thread::sleep(*time),
                Self::Hanging(address) => {
                    let mut socket = TcpStream::connect(*address).await.unwrap();
                    let _ = socket.read_u8().await;
                }
            }
            Err(Failure::Interrupted)
        }
        async fn page(&mut self, _: &str, _: Position<'_>, _: usize) -> Result<Batch, Failure> {
            unreachable!()
        }
        async fn write(&mut self, _: &str, _: &Mutation) -> Written {
            unreachable!()
        }
        async fn observe(&mut self, _: &str, _: &str) -> Result<Option<Marks>, Failure> {
            unreachable!()
        }
        fn disconnect(&mut self) {}
    }

    #[test]
    fn drop_releases_profile_and_unlock_reports_cause() {
        let (_tmp, dir, _) = profile();
        let wrong = Session::unlock(
            dir.clone(),
            Zeroizing::new("wrong".into()),
            synthetic(),
            smtp::connect,
        );
        assert_eq!(wrong.err(), Some(Error::Unreadable));
        let session = Session::unlock(dir.clone(), pass(), synthetic(), smtp::connect).unwrap();
        let busy = Session::unlock(dir.clone(), pass(), synthetic(), smtp::connect);
        assert_eq!(busy.err(), Some(Error::Busy));
        drop(session);
        assert!(Store::unlock(&dir, PASS).is_ok());
    }

    #[test]
    fn lock_cancels_a_server_that_never_answers() {
        let (_tmp, dir, pass) = profile();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let mailboxes = vec![(1, Stuck::Hanging(address))];
        let session = Session::unlock(dir.clone(), pass, mailboxes, smtp::connect).unwrap();
        let (mut peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(LOCK_DEADLINE)).unwrap();
        let start = Instant::now();
        assert!(matches!(session.lock().unwrap(), Closed::Locked));
        assert!(start.elapsed() < LOCK_DEADLINE);
        assert_eq!(peer.read(&mut [0]).unwrap(), 0, "socket closed on lock");
        assert!(Store::unlock(&dir, PASS).is_ok());
    }

    #[test]
    fn lock_stops_cleanup_and_a_later_session_finishes_it() {
        let (_tmp, dir, pass) = profile();
        let mut store = Store::unlock(&dir, PASS).unwrap();
        let scope = store.bind(1, "INBOX").unwrap();
        let items: Vec<_> = (0..1000)
            .map(|item| {
                let words = (0..1200).map(|w| format!("w{:x} ", (w * 7919 + item * 31) % 50_000));
                (item.to_string(), words.collect::<String>())
            })
            .collect();
        let none = Marks::default();
        let changes: Vec<_> = items
            .iter()
            .map(|(id, body)| Change::Put {
                id,
                body,
                marks: &none,
            })
            .collect();
        let base = store.checkpoint(scope).unwrap();
        let base = store
            .apply(&base, Page::Complete("old".into()), &changes)
            .unwrap();
        store.apply(&base, Page::Reset, &[]).unwrap();
        assert!(!store.search(scope, "w0").unwrap().is_empty());
        drop(store);

        // The first snapshot publishes at once and leaves 1000 indexed rows to clean up.
        let session =
            Session::unlock(dir.clone(), pass.clone(), synthetic(), smtp::connect).unwrap();
        thread::sleep(Duration::from_millis(200));
        let start = Instant::now();
        assert!(matches!(session.lock().unwrap(), Closed::Locked));
        let elapsed = start.elapsed();
        println!("locked during cleanup after {elapsed:?}");
        assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");

        let mut store = Store::unlock(&dir, PASS).unwrap();
        assert_eq!(
            store.checkpoint(scope).unwrap().cursor(),
            Some("synthetic-v1")
        );
        assert_eq!(store.search(scope, "synthetic").unwrap(), ["1"]);
        assert!(store.search(scope, "w0").unwrap().is_empty());
        assert!(store.clean(1).unwrap(), "cleanup had already finished");
        drop(store);

        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let session =
                Session::unlock(dir.clone(), pass.clone(), synthetic(), smtp::connect).unwrap();
            thread::sleep(Duration::from_secs(2));
            assert!(matches!(session.lock().unwrap(), Closed::Locked));
            if !Store::unlock(&dir, PASS).unwrap().clean(1).unwrap() {
                break;
            }
            assert!(Instant::now() < deadline, "cleanup never finished");
        }
    }

    #[test]
    fn blocked_network_thread_cannot_keep_the_store_open() {
        let (_tmp, dir, pass) = profile();
        let stuck = Stuck::Blocking(LOCK_DEADLINE + Duration::from_secs(2));
        let session = Session::unlock(dir.clone(), pass, vec![(1, stuck)], smtp::connect).unwrap();
        thread::sleep(Duration::from_millis(50));
        let Closed::Stuck(draining) = session.lock().unwrap() else {
            panic!("expected a stuck network thread");
        };
        assert!(!draining.is_finished());
        assert!(Store::unlock(&dir, PASS).is_ok());
    }

    /// The status reply blocks the storage thread until it is received here, so an answered
    /// claim proves that submissions overtake events that were queued first.
    #[test]
    fn submissions_overtake_queued_events_and_failures_show_in_status() {
        let (_tmp, dir, _) = profile();
        let mut store = Store::unlock(&dir, PASS).unwrap();
        let out = Outgoing {
            id: [1; 16],
            sender: "me@example.test",
            recipients: &["a"],
            message: b"synthetic",
        };
        store.queue(1, &out, 0).unwrap();
        let (events, rx) = mpsc::channel(8);
        let (requests, submissions) = std_mpsc::channel();
        let (status, statuses) = std_mpsc::sync_channel(0);
        let (claim, claimed) = oneshot::channel();
        events.try_send(Event::Status(status.clone())).unwrap();
        requests.send(Request::Claim(1, claim)).unwrap();
        let writer = thread::spawn(move || {
            let queue = Queue::new(submissions, Arc::default());
            write_events(store, rx, queue, &AtomicBool::new(false), BTreeMap::new());
        });
        let attempt = claimed.blocking_recv().unwrap().unwrap();
        assert!(!statuses.recv().unwrap().contains("outbox"));

        // The same step twice is a conflict, which storage refuses.
        let code = 250;
        let ok = Reply {
            code,
            enhanced: None,
        };
        for expected in [true, false] {
            let (begin, begun) = oneshot::channel();
            let replies = vec![("a".to_owned(), ok)];
            requests
                .send(Request::Begin(attempt.clone(), replies, begin))
                .unwrap();
            events.try_send(Event::Wake).unwrap();
            assert_eq!(begun.blocking_recv(), Ok(expected));
        }
        events.try_send(Event::Status(status)).unwrap();
        assert!(statuses.recv().unwrap().ends_with("outbox=1:storage-error"));
        drop((events, requests));
        writer.join().unwrap();
    }
}
