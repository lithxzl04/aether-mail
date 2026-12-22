//! One unlocked profile: a storage thread plus a network runtime thread.
//! See ADR-0005 for lock ordering and cancellation.
use crate::outbox::{self, Outbox, Queue, Transport};
use aether_core::Scope;
use aether_storage::{Account, Change, Error, Interrupter, Marks, Page, Store};
use std::{
    future::Future,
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
    time::sleep,
};
use zeroize::Zeroizing;

/// Dead rows removed per turn between events. Rows do not bound the time of a turn, because
/// FTS5 merges and WAL checkpoints land in some turns (T16). Lock interrupts a turn.
const CLEAN_BATCH: usize = 25;

/// Longest a lock waits for network tasks after the store has closed.
pub const LOCK_DEADLINE: Duration = Duration::from_secs(2);

/// Fetch futures are dropped at an await point when the session locks. They must
/// never block the runtime thread, and a dropped request has an unknown outcome.
pub trait Provider: Send + 'static {
    fn fetch(&mut self) -> impl Future<Output = io::Result<&'static str>> + Send;
}

pub struct SyntheticProvider {
    body: &'static str,
    disconnects_left: u32,
}

impl Provider for SyntheticProvider {
    async fn fetch(&mut self) -> io::Result<&'static str> {
        if self.disconnects_left > 0 {
            self.disconnects_left -= 1;
            return Err(io::ErrorKind::ConnectionReset.into());
        }
        Ok(self.body)
    }
}

pub fn synthetic() -> Vec<SyntheticProvider> {
    vec![
        SyntheticProvider {
            body: "synthetic alpha",
            disconnects_left: 0,
        },
        SyntheticProvider {
            body: "synthetic beta",
            disconnects_left: 2,
        },
    ]
}

pub enum Event {
    Retry(usize, u32),
    Snapshot(usize, &'static str),
    Status(std_mpsc::SyncSender<String>),
    Lock,
    /// A submission request is waiting in its own channel.
    Wake,
}

fn backoff(failures: u32, random: u64) -> Duration {
    let ceiling = (1000_u64 << failures.saturating_sub(1).min(6)).min(60_000);
    Duration::from_millis(ceiling / 2 + random % (ceiling / 2 + 1))
}

async fn account<P: Provider>(index: usize, mut provider: P, events: mpsc::Sender<Event>) {
    let mut failures = 0u32;
    loop {
        let (event, delay) = match provider.fetch().await {
            Ok(body) => {
                failures = 0;
                (Event::Snapshot(index, body), Duration::from_secs(30))
            }
            Err(_) => {
                failures = failures.saturating_add(1);
                (
                    Event::Retry(index, failures),
                    backoff(failures, getrandom::u64().unwrap_or(0)),
                )
            }
        };
        if events.send(event).await.is_err() {
            return;
        }
        sleep(delay).await;
    }
}

fn synchronize(store: &mut Store, index: usize, body: &str) -> aether_storage::Result<String> {
    let scope = Scope {
        account: index as u64 + 1,
        id: 1,
    };
    let base = store.checkpoint(scope)?;
    let checkpoint = match base.cursor() {
        Some("synthetic-v1") => base,
        None if store.continuation(scope)?.is_none() => store.apply(
            &base,
            Page::Complete("synthetic-v1".into()),
            &[Change::Put {
                id: "1",
                body,
                marks: &Marks::default(),
            }],
        )?,
        _ => return Ok("unexpected-state".into()),
    };
    Ok(format!("synced@{}", checkpoint.revision()))
}

fn write_events(
    mut store: Store,
    mut rx: mpsc::Receiver<Event>,
    mut outbox: Queue,
    lock: &AtomicBool,
    n: usize,
) {
    let mut states = vec!["starting".to_owned(); n];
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
                // Any error, including an interrupt, pauses cleanup until the next snapshot.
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
            Event::Retry(i, count) => states[i] = format!("backoff-{count}"),
            Event::Snapshot(i, body) => {
                states[i] =
                    synchronize(&mut store, i, body).unwrap_or_else(|_| "storage-error".into());
                dirty = true;
            }
            Event::Status(reply) => {
                let accounts: Vec<_> = states
                    .iter()
                    .enumerate()
                    .map(|(i, state)| format!("{}={state}", i + 1))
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
    pub fn unlock<P: Provider, T: Transport>(
        path: PathBuf,
        pass: Zeroizing<String>,
        providers: Vec<P>,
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
        let count = providers.len();
        let writer = thread::Builder::new()
            .name("storage".into())
            .spawn(move || {
                let result = Store::unlock(&path, &pass);
                drop(pass);
                match result.and_then(|store| Ok((store.accounts()?, store))) {
                    Ok((accounts, store)) => {
                        if ready.send(Ok((store.interrupter(), accounts))).is_ok() {
                            write_events(store, rx, queue, &flag, count);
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
        let transports = connect(accounts)?;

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
                    for (index, provider) in providers.into_iter().enumerate() {
                        tasks.spawn(account(index, provider, sender.clone()));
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
    use crate::{outbox::Request, smtp};
    use aether_storage::{Outgoing, Reply};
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

    /// Blocks the runtime thread, like a provider that ignores cancellation.
    pub(crate) struct Blocking(pub Duration);

    impl Provider for Blocking {
        async fn fetch(&mut self) -> io::Result<&'static str> {
            thread::sleep(self.0);
            Ok("late")
        }
    }

    struct Hanging(std::net::SocketAddr);

    impl Provider for Hanging {
        async fn fetch(&mut self) -> io::Result<&'static str> {
            let mut socket = TcpStream::connect(self.0).await?;
            socket.read_u8().await?;
            Ok("never")
        }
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
    fn lock_cancels_a_provider_that_never_answers() {
        let (_tmp, dir, pass) = profile();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let session =
            Session::unlock(dir.clone(), pass, vec![Hanging(address)], smtp::connect).unwrap();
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
        let scope = Scope { account: 1, id: 1 };
        let mut store = Store::unlock(&dir, PASS).unwrap();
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
        let providers = vec![Blocking(LOCK_DEADLINE + Duration::from_secs(2))];
        let session = Session::unlock(dir.clone(), pass, providers, smtp::connect).unwrap();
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
            write_events(store, rx, queue, &AtomicBool::new(false), 0);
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

    #[test]
    fn retries_grow_with_jitter_and_saturate() {
        for (attempt, max) in [(1, 1000), (2, 2000), (3, 4000), (u32::MAX, 60000)] {
            assert_eq!(backoff(attempt, 0).as_millis(), max / 2);
            assert_eq!(backoff(attempt, max as u64 / 2).as_millis(), max);
        }
    }
}
