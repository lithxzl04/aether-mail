//! Sends queued mail: one task per account on the network thread, and the storage thread's
//! side of each step. See ADR-0007 and .agents/design/submission.md.
use crate::{
    hold,
    mailbox::{Failure, HOLD, Wishes},
    session::Event,
};
use aether_storage::{Attempt, Ended, Error, Interrupter, Reply, Store};
use std::{
    collections::BTreeMap,
    future::Future,
    sync::{Arc, Mutex, mpsc as std_mpsc},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::{mpsc, oneshot},
    time::timeout,
};

/// How long a lock waits for the final reply to content that may already have been sent
/// (ADR-0006: 1–2 s to start with).
pub const LOCK_GRACE: Duration = Duration::from_secs(2);

/// Longest time between looks at the queue. A new message ends the wait.
const POLL: Duration = if cfg!(test) {
    Duration::from_millis(50)
} else {
    Duration::from_secs(30)
};
/// Bound on preparation. No delivery is possible yet, so giving up is a safe retry.
const OPEN_LIMIT: Duration = if cfg!(test) {
    Duration::from_secs(1)
} else {
    Duration::from_secs(300)
};

/// The first wait before another attempt, in seconds, and how often it doubles.
const RETRY: u64 = 15 * 60;
const DOUBLINGS: u32 = 6;

/// What the status calls a server whose certificate is not trusted.
pub const UNTRUSTED: &str = "untrusted-certificate";

/// RCPT replies by address.
pub type Replies = Vec<(String, Reply)>;

pub enum Opened<D> {
    /// Ready for delivery. Lists the result for every envelope recipient.
    Ready(D, Replies),
    /// The attempt ended before delivery. Lists the replies that name a recipient.
    NotSent(Replies),
    /// The server's certificate is not valid for it, so nothing was sent.
    Untrusted,
    /// The server does not accept the account's credentials.
    LoginRefused,
}

/// Sends one attempt over a new connection. Futures are dropped at an await point when the
/// session locks, and must never block the runtime thread.
pub trait Transport: Send + 'static {
    /// An account failure reported by the last attempt, separate from its delivery outcome.
    fn take_failure(&mut self) -> Option<Failure> {
        None
    }
    /// A transaction awaiting the durable permission to deliver.
    type Data: Send;
    /// May upload a draft, but must do nothing that could deliver it.
    fn open(&mut self, attempt: &Attempt) -> impl Future<Output = Opened<Self::Data>> + Send;
    /// Deliver once. `None` if acceptance is uncertain. Must end by itself if
    /// the server stops answering.
    fn content(
        &mut self,
        data: Self::Data,
        message: &[u8],
    ) -> impl Future<Output = Option<Reply>> + Send;
}

pub enum Outcome {
    NotSent(Replies),
    Untrusted,
    LoginRefused,
    Final(Reply),
    Unknown,
}

/// A step the storage thread must make durable. A dropped answer means the session locked.
pub enum Request {
    /// Without one that is due now, answers when the next one is.
    Claim(u64, oneshot::Sender<Result<Arc<Attempt>, Option<u64>>>),
    /// Answers whether content may be sent.
    Begin(Arc<Attempt>, Replies, oneshot::Sender<bool>),
    End(Arc<Attempt>, Outcome),
}

/// The network side of the storage thread's priority queue. Each account has at most an
/// `End` and the next `Claim` queued, so the unbounded channel stays small.
#[derive(Clone)]
pub struct Outbox {
    pub requests: std_mpsc::Sender<Request>,
    pub events: mpsc::Sender<Event>,
}

impl Outbox {
    fn send(&self, request: Request) {
        // Fails only once the session is locked, which the caller sees as a dropped answer.
        let _ = self.requests.send(request);
        // The storage thread sleeps on the event queue. If that is full, it is already awake.
        let _ = self.events.try_send(Event::Wake);
    }

    async fn ask<T>(&self, request: impl FnOnce(oneshot::Sender<T>) -> Request) -> Option<T> {
        let (answer, answered) = oneshot::channel();
        self.send(request(answer));
        answered.await.ok()
    }
}

pub enum Step {
    /// How long until the next message is due, if there is one.
    Idle(Option<Duration>),
    /// Whether the server took the message for somebody.
    Attempted(bool),
    Locked,
    Failed(Failure),
}

/// Run at most one attempt. The login owner must honor server pauses before calling this.
pub async fn send_one<T: Transport>(account: u64, transport: &mut T, outbox: &Outbox) -> Step {
    let attempt = match outbox.ask(|answer| Request::Claim(account, answer)).await {
        Some(Ok(attempt)) => attempt,
        Some(Err(due)) => {
            // At least a second, whatever the clock does.
            let left = |due: u64| Duration::from_secs(due.saturating_sub(now()).max(1));
            return Step::Idle(due.map(left));
        }
        None => return Step::Locked,
    };
    let outcome = match timeout(OPEN_LIMIT, transport.open(&attempt)).await {
        Ok(Opened::Ready(data, replies)) => {
            let begin = |answer| Request::Begin(attempt.clone(), replies, answer);
            match outbox.ask(begin).await {
                Some(true) => match transport.content(data, &attempt.message).await {
                    Some(reply) => Outcome::Final(reply),
                    None => Outcome::Unknown,
                },
                Some(false) => Outcome::NotSent(Vec::new()),
                None => return Step::Locked,
            }
        }
        Ok(Opened::NotSent(replies)) => Outcome::NotSent(replies),
        Ok(Opened::Untrusted) => Outcome::Untrusted,
        Ok(Opened::LoginRefused) => {
            outbox.send(Request::End(attempt, Outcome::LoginRefused));
            return Step::Failed(Failure::LoginRefused);
        }
        Err(_) => Outcome::NotSent(Vec::new()),
    };
    let accepted = matches!(outcome, Outcome::Final(reply) if reply.code / 100 == 2);
    outbox.send(Request::End(attempt, outcome));
    transport
        .take_failure()
        .map_or(Step::Attempted(accepted), Step::Failed)
}

/// A separate SMTP login runs until lock or a refused login.
pub async fn submit<T: Transport>(
    account: u64,
    mut transport: T,
    outbox: Outbox,
    wishes: Arc<Wishes>,
) {
    loop {
        match send_one(account, &mut transport, &outbox).await {
            Step::Idle(left) => {
                let most = left.map_or(POLL, |left| left.min(POLL));
                let _ = timeout(most, wishes.mail.notified()).await;
            }
            // Its copy may be missing in the Sent folder.
            Step::Attempted(true) => wishes.change(),
            Step::Attempted(false) => {}
            Step::Locked | Step::Failed(_) => return,
        }
    }
}

/// Doubles from 15 minutes, with jitter in the upper half. The 7 waits between 8 attempts
/// take 16 to 32 hours, 24 on average. Full jitter could spend every attempt within minutes.
fn retry_delay(tries: u32, random: u64) -> u64 {
    let ceiling = RETRY << tries.saturating_sub(1).min(DOUBLINGS);
    ceiling / 2 + random % (ceiling / 2 + 1)
}

fn now() -> u64 {
    since_1970().as_secs()
}

/// Zero if the clock is set before that.
pub fn since_1970() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

/// Interrupts the storage thread, but not while it commits the outcome of an attempt. An
/// interrupt must never turn a known outcome into an unknown one.
pub fn interrupt(interrupter: &Interrupter, shield: &Mutex<()>) {
    let _shield = hold(shield);
    interrupter.interrupt();
}

/// The storage thread's side.
pub struct Queue {
    requests: std_mpsc::Receiver<Request>,
    /// Held while an outcome is committed. See [`interrupt`].
    shield: Arc<Mutex<()>>,
    /// Attempts whose content may have been sent and whose outcome is not committed.
    sending: usize,
    /// What keeps an account's mail from being sent. Until the next unlock: a step that could
    /// not be stored, or refused credentials. Until a later attempt gets past it: a certificate
    /// that is not trusted.
    pub problems: BTreeMap<u64, &'static str>,
}

impl Queue {
    pub fn new(requests: std_mpsc::Receiver<Request>, shield: Arc<Mutex<()>>) -> Self {
        Self {
            requests,
            shield,
            sending: 0,
            problems: BTreeMap::new(),
        }
    }

    /// Handles one request. False if none was waiting.
    pub fn step(&mut self, store: &mut Store) -> bool {
        let Ok(request) = self.requests.try_recv() else {
            return false;
        };
        let account = match &request {
            Request::Claim(account, _) => *account,
            Request::Begin(attempt, ..) | Request::End(attempt, _) => attempt.account,
        };
        let result = match request {
            Request::Claim(account, answer) => {
                let mut claim = || {
                    let time = now();
                    store.limit_waits(account, time, HOLD.as_secs(), RETRY << DOUBLINGS)?;
                    match store.claim_submission(account, time)? {
                        Some(attempt) => Ok(Ok(Arc::new(attempt))),
                        None => store.next_submission(account).map(Err),
                    }
                };
                let (attempt, result) = match claim() {
                    Ok(attempt) => (attempt, Ok(())),
                    Err(error) => (Err(None), Err(error)),
                };
                let _ = answer.send(attempt);
                result
            }
            Request::Begin(attempt, replies, answer) => {
                let result = store.begin_content(&attempt, &borrowed(&replies), retry_at(&attempt));
                // Count it before the network side can act on the answer.
                self.sending += usize::from(result.is_ok());
                let _ = answer.send(result.is_ok());
                result
            }
            Request::End(attempt, outcome) => {
                let shield = self.shield.clone();
                let _shield = hold(&shield);
                self.end(store, &attempt, &outcome)
            }
        };
        // `Begin` returns InvalidInput for a server reply outside the protocol. The attempt
        // then ends as unsent.
        if !matches!(result, Ok(()) | Err(Error::InvalidInput)) {
            self.problems.insert(account, "storage-error");
        }
        true
    }

    /// Requires the shield.
    fn end(
        &mut self,
        store: &mut Store,
        attempt: &Attempt,
        outcome: &Outcome,
    ) -> aether_storage::Result<()> {
        let account = attempt.account;
        if self.problems.get(&account) == Some(&UNTRUSTED) {
            self.problems.remove(&account);
        }
        match outcome {
            Outcome::Final(_) | Outcome::Unknown => self.sending = self.sending.saturating_sub(1),
            Outcome::LoginRefused => {
                self.problems.insert(account, "login-refused");
            }
            Outcome::Untrusted => {
                self.problems.entry(account).or_insert(UNTRUSTED);
            }
            Outcome::NotSent(_) => {}
        }
        let at = retry_at(attempt);
        let mut end = |ended: Ended<'_>| store.end_attempt(attempt, ended, at);
        let (result, fallback) = match outcome {
            Outcome::NotSent(replies) => {
                (end(Ended::NotSent(&borrowed(replies))), Ended::NotSent(&[]))
            }
            Outcome::Untrusted | Outcome::LoginRefused => {
                (end(Ended::NotSent(&[])), Ended::NotSent(&[]))
            }
            Outcome::Final(reply) => (end(Ended::Final(*reply)), Ended::Unknown),
            Outcome::Unknown => (end(Ended::Unknown), Ended::Unknown),
        };
        match result {
            // The server sent a reply outside the protocol.
            Err(Error::InvalidInput) => end(fallback),
            result => result,
        }
    }

    /// After a lock request: waits for outcomes of content that may have been sent. Every
    /// other request is dropped, which tells its task to stop.
    pub fn grace(&mut self, store: &mut Store) {
        let shield = self.shield.clone();
        let _shield = hold(&shield);
        let until = Instant::now() + LOCK_GRACE;
        while self.sending > 0 {
            let left = until.saturating_duration_since(Instant::now());
            match self.requests.recv_timeout(left) {
                // A failure leaves the attempt `sending`, which the next unlock makes unknown.
                Ok(Request::End(attempt, outcome)) => {
                    let _ = self.end(store, &attempt, &outcome);
                }
                Ok(_) => {}
                Err(_) => return,
            }
        }
    }
}

fn borrowed(replies: &Replies) -> Vec<(&str, Reply)> {
    replies.iter().map(|(a, r)| (a.as_str(), *r)).collect()
}

fn retry_at(attempt: &Attempt) -> u64 {
    now() + retry_delay(attempt.tries, getrandom::u64().unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{
        Closed, Session,
        tests::{PASS, pass, profile, sending},
    };
    use aether_storage::{Outgoing, RecipientState, RecipientStatus, Resolution};
    use std::{
        io::{BufRead, BufReader, Write},
        net::{SocketAddr, TcpListener},
        path::Path,
        process,
        sync::atomic::{AtomicBool, Ordering},
        thread::{self, JoinHandle},
    };
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader as AsyncReader},
        net::TcpStream,
    };

    const MESSAGE: &str = "Subject: synthetic\r\n\r\nfrozen body\r\n";
    const ID: [u8; 16] = [5; 16];

    /// Where a crash test ends the process.
    #[derive(Clone, Copy, PartialEq)]
    enum Exit {
        Never,
        BeforeData,
        BeforeContent,
        AfterContent,
        AfterReply,
    }

    /// Plaintext SMTP without extensions, for loopback only. Messages must not contain a
    /// line that starts with a dot.
    struct Smtp(SocketAddr, Exit);

    type Socket = AsyncReader<TcpStream>;

    async fn reply(socket: &mut Socket) -> Option<Reply> {
        let mut line = String::new();
        socket.read_line(&mut line).await.ok()?;
        let code = line.get(..3)?.parse().ok()?;
        let enhanced = None;
        Some(Reply { code, enhanced })
    }

    async fn command(socket: &mut Socket, line: String) -> Option<Reply> {
        let line = format!("{line}\r\n");
        socket.write_all(line.as_bytes()).await.ok()?;
        reply(socket).await
    }

    impl Smtp {
        fn exit(&self, here: Exit) {
            if self.1 == here {
                process::exit(42);
            }
        }

        /// `None` if the connection failed or nobody was accepted.
        async fn envelope(&self, attempt: &Attempt, replies: &mut Replies) -> Option<Socket> {
            let mut socket = AsyncReader::new(TcpStream::connect(self.0).await.ok()?);
            reply(&mut socket).await?;
            command(&mut socket, "EHLO client.test".into()).await?;
            command(&mut socket, format!("MAIL FROM:<{}>", attempt.sender)).await?;
            for address in &attempt.recipients {
                let answer = command(&mut socket, format!("RCPT TO:<{address}>")).await?;
                replies.push((address.clone(), answer));
            }
            if replies.iter().all(|(_, r)| r.code / 100 != 2) {
                return None;
            }
            self.exit(Exit::BeforeData);
            let answer = command(&mut socket, "DATA".into()).await?;
            (answer.code == 354).then_some(socket)
        }
    }

    impl Transport for Smtp {
        type Data = Socket;

        async fn open(&mut self, attempt: &Attempt) -> Opened<Socket> {
            let mut replies = Vec::new();
            match self.envelope(attempt, &mut replies).await {
                Some(socket) => Opened::Ready(socket, replies),
                None => Opened::NotSent(replies),
            }
        }

        async fn content(&mut self, mut socket: Socket, message: &[u8]) -> Option<Reply> {
            self.exit(Exit::BeforeContent);
            socket.write_all(message).await.ok()?;
            socket.write_all(b".\r\n").await.ok()?;
            self.exit(Exit::AfterContent);
            let answer = reply(&mut socket).await;
            self.exit(Exit::AfterReply);
            answer
        }
    }

    /// How the server answers once the envelope is done.
    #[derive(Clone, Copy)]
    enum Peer {
        Final(&'static str),
        LateFinal(&'static str, Duration),
        /// Reads the content, then closes.
        DropFinal,
        SilentFinal,
        LateData(Duration),
        SilentData,
    }

    /// What one connection delivered: the accepted recipients and the content.
    type Delivery = (Vec<String>, String);

    /// Serves one connection. A recipient starting with a gets 250, b 450, c 550 and any
    /// other 399. Reports reaching DATA and the end of the content.
    fn serve(peer: Peer) -> (SocketAddr, std_mpsc::Receiver<()>, JoinHandle<Delivery>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let (reached, stages) = std_mpsc::channel();
        let thread = thread::spawn(move || {
            let mut socket = BufReader::new(listener.accept().unwrap().0);
            let mut delivery = Delivery::default();
            let say = |text: &str| write!(socket.get_ref(), "{text}\r\n").unwrap_or(());
            say("220 mock.test");
            let mut content = false;
            loop {
                let mut line = String::new();
                if socket.read_line(&mut line).unwrap_or(0) == 0 {
                    return delivery;
                }
                let say = |text: &str| write!(socket.get_ref(), "{text}\r\n").unwrap_or(());
                if content {
                    if line != ".\r\n" {
                        delivery.1 += &line;
                        continue;
                    }
                    content = false;
                    let _ = reached.send(());
                    match peer {
                        Peer::Final(text) => say(text),
                        Peer::LateFinal(text, delay) => {
                            thread::sleep(delay);
                            say(text);
                        }
                        Peer::DropFinal => return delivery,
                        _ => {}
                    }
                } else if let Some(to) = line.strip_prefix("RCPT TO:<") {
                    say(match &to[..1] {
                        "a" => {
                            delivery.0.push(to.trim_end().trim_end_matches('>').into());
                            "250 ok"
                        }
                        "b" => "450 busy",
                        "c" => "550 no",
                        _ => "399 odd",
                    });
                } else if line == "DATA\r\n" {
                    let _ = reached.send(());
                    if let Peer::LateData(delay) = peer {
                        thread::sleep(delay);
                    }
                    if !matches!(peer, Peer::SilentData) {
                        say("354 go");
                        content = true;
                    }
                } else {
                    say("250 ok");
                }
            }
        });
        (address, stages, thread)
    }

    fn queue(store: &mut Store, account: u64, recipients: &[&str], message: &str) {
        let out = Outgoing {
            id: ID,
            sender: "me@example.test",
            recipients,
            message: message.as_bytes(),
        };
        store.queue(account, &out, 0).unwrap();
    }

    fn open(dir: &Path) -> Store {
        Store::unlock(dir, PASS).unwrap()
    }

    fn unlock(dir: &Path, transports: Vec<(u64, Smtp)>) -> Session {
        Session::unlock(dir.into(), pass(), sending(transports)).unwrap()
    }

    fn recipients(store: &Store, account: u64) -> Vec<RecipientStatus> {
        store.outbox(account).unwrap().remove(0).recipients
    }

    fn states(store: &Store, account: u64) -> Vec<RecipientState> {
        let all = recipients(store, account);
        all.into_iter().map(|r| r.state).collect()
    }

    #[test]
    fn mail_leaves_soon_although_the_clock_was_set_back() {
        let (_tmp, dir, _) = profile();
        let mut store = Store::unlock(&dir, PASS).unwrap();
        let out = Outgoing {
            id: ID,
            sender: "me@example.test",
            recipients: &["a"],
            message: MESSAGE.as_bytes(),
        };
        store.queue(1, &out, now() + 7 * 3600).unwrap();
        let (requests, waiting) = std_mpsc::channel();
        let (claim, claimed) = oneshot::channel();
        requests.send(Request::Claim(1, claim)).unwrap();
        assert!(Queue::new(waiting, Arc::default()).step(&mut store));
        let Err(Some(due)) = claimed.blocking_recv().unwrap() else {
            panic!("it is still held back for the user");
        };
        assert!(due <= now() + HOLD.as_secs(), "{due}");
    }

    #[test]
    fn replies_decide_each_recipient_and_nothing_is_sent_twice() {
        use RecipientState::*;
        let (_tmp, dir, _) = profile();
        let cases: [(Peer, &[&str], &[RecipientState]); 9] = [
            (
                Peer::Final("250 ok"),
                &["a", "b", "c"],
                &[Accepted, Deferred, Refused],
            ),
            (Peer::Final("451 later"), &["a"], &[Deferred]),
            (Peer::Final("554 no"), &["a"], &[Refused]),
            // Not a possible final reply, so nobody knows what the server did.
            (Peer::Final("354 odd"), &["a"], &[Unknown]),
            (Peer::DropFinal, &["a"], &[Unknown]),
            (Peer::Final("250 ok"), &["b", "c"], &[Deferred, Refused]),
            (Peer::Final("250 ok"), &["a", "x"], &[Deferred, Deferred]),
            (Peer::Final("250 ok"), &["x"], &[Deferred]),
            (Peer::SilentData, &["a"], &[Deferred]),
        ];
        let mut store = open(&dir);
        let mut addresses = Vec::new();
        let mut servers = Vec::new();
        for (account, (peer, to, _)) in (1..).zip(cases) {
            queue(&mut store, account, to, MESSAGE);
            let (address, _, server) = serve(peer);
            addresses.push((account, address));
            servers.push(server);
        }
        // No server at all.
        queue(&mut store, 10, &["a"], MESSAGE);
        drop(store);
        let closed = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        addresses.push((10, closed.local_addr().unwrap()));
        drop(closed);
        let transports = || {
            let smtp = |&(account, address)| (account, Smtp(address, Exit::Never));
            addresses.iter().map(smtp).collect::<Vec<_>>()
        };

        let start = now();
        let session = unlock(&dir, transports());
        thread::sleep(OPEN_LIMIT + Duration::from_millis(1500));
        assert!(matches!(session.lock().unwrap(), Closed::Locked));
        let end = now();
        let delivered: Vec<Delivery> = servers.into_iter().map(|s| s.join().unwrap()).collect();
        assert_eq!(delivered[0], (vec!["a".to_owned()], MESSAGE.to_owned()));
        for untouched in [5, 6, 7, 8] {
            assert_eq!(
                delivered[untouched].1, "",
                "no content without a 354 and its commit"
            );
        }

        // A second session finds nothing due and nothing it may send again.
        let session = unlock(&dir, transports());
        thread::sleep(Duration::from_millis(500));
        assert!(matches!(session.lock().unwrap(), Closed::Locked));
        let mut store = open(&dir);
        for (account, (_, _, expected)) in (1..)
            .zip(cases)
            .chain([(10, (Peer::DropFinal, &[] as &[_], &[Deferred] as &[_]))])
        {
            for (status, expected) in recipients(&store, account).iter().zip(expected) {
                assert_eq!(
                    (status.state, status.attempts),
                    (*expected, 1),
                    "account {account}"
                );
                if status.state == Deferred {
                    assert!(
                        (start + 450..=end + 900).contains(&status.due),
                        "{status:?}"
                    );
                }
            }
        }
        let retry = store.claim_submission(1, end + 900).unwrap().unwrap();
        assert_eq!(retry.recipients, ["b"]);
    }

    #[test]
    fn lock_before_content_is_immediate_and_leaves_the_message_queued() {
        let (_tmp, dir, _) = profile();
        queue(&mut open(&dir), 1, &["a"], MESSAGE);
        let (address, stages, server) = serve(Peer::SilentData);
        let session = unlock(&dir, vec![(1, Smtp(address, Exit::Never))]);
        stages.recv().unwrap();
        let start = Instant::now();
        assert!(matches!(session.lock().unwrap(), Closed::Locked));
        assert!(start.elapsed() < LOCK_GRACE / 2, "{:?}", start.elapsed());
        assert_eq!(server.join().unwrap().1, "");
        assert_eq!(states(&open(&dir), 1), [RecipientState::Queued]);
    }

    #[test]
    fn lock_waits_for_a_final_reply_and_its_commit() {
        let (_tmp, dir, _) = profile();
        // Deleting the bytes of a large message must not delay the lock.
        let large = "x".repeat(998) + "\r\n";
        queue(&mut open(&dir), 1, &["a"], &large.repeat(40_000));
        let delay = Duration::from_millis(700);
        let (address, stages, server) = serve(Peer::LateFinal("250 ok", delay));
        let session = unlock(&dir, vec![(1, Smtp(address, Exit::Never))]);
        stages.recv().unwrap();
        stages.recv().unwrap();
        let start = Instant::now();
        assert!(matches!(session.lock().unwrap(), Closed::Locked));
        let elapsed = start.elapsed();
        println!("locked {elapsed:?} after the content, reply after {delay:?}");
        assert!(elapsed > delay / 2 && elapsed < LOCK_GRACE, "{elapsed:?}");
        assert_eq!(server.join().unwrap().1.len(), 40_000_000);
        assert_eq!(states(&open(&dir), 1), [RecipientState::Accepted]);
    }

    #[test]
    fn interrupts_never_lose_a_known_outcome() {
        let (_tmp, dir, _) = profile();
        let mut store = open(&dir);
        let (code, enhanced) = (250, None);
        let ok = Reply { code, enhanced };
        let (requests, waiting) = std_mpsc::channel();
        for account in 1..=40 {
            queue(&mut store, account, &["a"], MESSAGE);
            let attempt = store.claim_submission(account, 0).unwrap().unwrap();
            store.begin_content(&attempt, &[("a", ok)], 0).unwrap();
            let end = Request::End(Arc::new(attempt), Outcome::Final(ok));
            requests.send(end).unwrap();
        }
        let shield = Arc::new(Mutex::new(()));
        let interrupter = store.interrupter();
        let mut queue = Queue::new(waiting, shield.clone());
        let done = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::Acquire) {
                    interrupt(&interrupter, &shield);
                    thread::sleep(Duration::from_micros(10));
                }
            });
            while queue.step(&mut store) {}
            done.store(true, Ordering::Release);
        });
        assert!(queue.problems.is_empty());
        for account in 1..=40 {
            assert_eq!(states(&store, account), [RecipientState::Accepted]);
        }
    }

    #[test]
    fn missed_grace_is_unknown_and_other_accounts_send_no_content() {
        let (_tmp, dir, _) = profile();
        let mut store = open(&dir);
        queue(&mut store, 1, &["a"], MESSAGE);
        queue(&mut store, 2, &["a"], MESSAGE);
        drop(store);
        let (silent, stages, first) = serve(Peer::SilentFinal);
        let (late, other, second) = serve(Peer::LateData(Duration::from_millis(800)));
        let smtp = |address| Smtp(address, Exit::Never);
        let session = unlock(&dir, vec![(1, smtp(silent)), (2, smtp(late))]);
        stages.recv().unwrap();
        stages.recv().unwrap();
        other.recv().unwrap();
        let start = Instant::now();
        assert!(matches!(session.lock().unwrap(), Closed::Locked));
        let elapsed = start.elapsed();
        assert!(
            elapsed >= LOCK_GRACE && elapsed < LOCK_GRACE + Duration::from_secs(1),
            "{elapsed:?}"
        );
        assert_eq!(first.join().unwrap().1, MESSAGE);
        assert_eq!(second.join().unwrap().1, "", "354 came after the lock");
        let mut store = open(&dir);
        assert_eq!(states(&store, 1), [RecipientState::Unknown]);
        assert_eq!(states(&store, 2), [RecipientState::Queued]);

        // Only the user's decision sends it again, with the same bytes.
        store
            .resolve_recipients(1, ID, &["a"], Resolution::SendAgain, now())
            .unwrap();
        drop(store);
        let (address, _, server) = serve(Peer::Final("250 ok"));
        let session = unlock(&dir, vec![(1, smtp(address))]);
        thread::sleep(Duration::from_millis(500));
        assert!(matches!(session.lock().unwrap(), Closed::Locked));
        assert_eq!(
            server.join().unwrap(),
            (vec!["a".to_owned()], MESSAGE.to_owned())
        );
        assert_eq!(states(&open(&dir), 1), [RecipientState::Accepted]);
    }

    /// Each case ends a child process at one boundary, without destructors.
    #[test]
    fn process_exit_at_each_boundary() {
        const NAME: &str = "outbox::tests::process_exit_at_each_boundary";
        let cases = [
            (Exit::BeforeData, RecipientState::Queued, ""),
            (Exit::BeforeContent, RecipientState::Unknown, ""),
            (Exit::AfterContent, RecipientState::Unknown, MESSAGE),
            (Exit::AfterReply, RecipientState::Unknown, MESSAGE),
        ];
        if let Ok(case) = std::env::var("AETHER_TEST_SUBMIT_EXIT") {
            let (case, address) = case.split_once(' ').unwrap();
            let exit = cases[case.parse::<usize>().unwrap()].0;
            let smtp = Smtp(address.parse().unwrap(), exit);
            let _session = unlock(Path::new("profile"), vec![(1, smtp)]);
            thread::sleep(Duration::from_secs(20));
            panic!("never reached the boundary");
        }
        thread::scope(|scope| {
            for (case, (_, expected, content)) in cases.into_iter().enumerate() {
                scope.spawn(move || {
                    let (tmp, dir, _) = profile();
                    queue(&mut open(&dir), 1, &["a"], MESSAGE);
                    let (address, _, server) = serve(Peer::Final("250 ok"));
                    let status = process::Command::new(std::env::current_exe().unwrap())
                        .args(["--exact", NAME])
                        .current_dir(tmp.path())
                        .env("AETHER_TEST_SUBMIT_EXIT", format!("{case} {address}"))
                        .status()
                        .unwrap();
                    assert_eq!(status.code(), Some(42), "case {case}");
                    assert_eq!(server.join().unwrap().1, content, "case {case}");
                    assert_eq!(states(&open(&dir), 1), [expected], "case {case}");

                    // The next session sends a queued message and leaves an unknown one alone.
                    let queued = expected == RecipientState::Queued;
                    let (address, stages, server) = serve(Peer::Final("250 ok"));
                    let session = unlock(&dir, vec![(1, Smtp(address, Exit::Never))]);
                    thread::sleep(Duration::from_millis(500));
                    assert!(matches!(session.lock().unwrap(), Closed::Locked));
                    assert_eq!(stages.try_recv().is_ok(), queued, "case {case}");
                    let after = if queued {
                        RecipientState::Accepted
                    } else {
                        expected
                    };
                    assert_eq!(states(&open(&dir), 1), [after], "case {case}");
                    if queued {
                        assert_eq!(server.join().unwrap().1, MESSAGE);
                    }
                });
            }
        });
    }

    #[test]
    fn a_certificate_problem_shows_until_a_later_attempt_gets_past_it() {
        /// Whether each attempt meets a certificate that is not trusted.
        struct Certificates(Vec<bool>);
        impl Transport for Certificates {
            type Data = ();
            async fn open(&mut self, _: &Attempt) -> Opened<()> {
                match self.0.pop() {
                    Some(true) => Opened::Untrusted,
                    _ => Opened::NotSent(Vec::new()),
                }
            }
            async fn content(&mut self, (): (), _: &[u8]) -> Option<Reply> {
                unreachable!()
            }
        }
        let (_tmp, dir, _) = profile();
        let mut store = Store::unlock(&dir, PASS).unwrap();
        for (account, id) in [(1, 1), (1, 2), (2, 1), (2, 2)] {
            let out = Outgoing {
                id: [id; 16],
                sender: "me@example.test",
                recipients: &["a"],
                message: MESSAGE.as_bytes(),
            };
            store.queue(account, &out, 0).unwrap();
        }
        drop(store);
        // Taken from the end: account 1 loses the problem, account 2 gets it.
        let transports = vec![
            (1, Certificates(vec![false, true])),
            (2, Certificates(vec![true, false])),
        ];
        let session = Session::unlock(dir.clone(), pass(), sending(transports)).unwrap();
        thread::sleep(Duration::from_millis(1000));
        let status = session.status().get();
        assert!(
            status.ends_with(" outbox=2:untrusted-certificate"),
            "{status}"
        );
        assert!(matches!(session.lock().unwrap(), Closed::Locked));
        let store = Store::unlock(&dir, PASS).unwrap();
        for submission in store
            .outbox(1)
            .unwrap()
            .iter()
            .chain(&store.outbox(2).unwrap())
        {
            let RecipientStatus {
                state, attempts, ..
            } = submission.recipients[0];
            assert_eq!((state, attempts), (RecipientState::Deferred, 1));
        }
    }

    #[test]
    fn eight_attempts_take_about_a_day() {
        let total = |random: fn(u64) -> u64| -> u64 {
            (1..8).map(|n| retry_delay(n, random(450 << (n - 1)))).sum()
        };
        let hours = [total(|_| 0), total(|half| half)].map(|seconds| seconds / 3600);
        assert_eq!(hours, [15, 31]);
        assert_eq!(retry_delay(1, 0), 450);
        assert_eq!(retry_delay(u32::MAX, 0), retry_delay(7, 0));
    }
}
