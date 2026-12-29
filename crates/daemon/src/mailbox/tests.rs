//! The driver against two in-memory servers with random faults (first run as trial D27), and
//! against scripted answers to a write.
use super::*;
use crate::smtp::Smtp;
use aether_storage::Operation;
use std::{
    collections::BTreeSet,
    sync::{PoisonError, atomic::AtomicUsize},
    thread::{self, JoinHandle},
};

const PASS: &str = "synthetic mailbox test";

/// A storage thread with the real priority queue for submissions.
struct Bench {
    _tmp: tempfile::TempDir,
    events: Option<mpsc::Sender<Event>>,
    requests: std::sync::mpsc::Sender<outbox::Request>,
    states: Arc<Mutex<Vec<String>>>,
    /// How many steps were not told to the window.
    quiet: Arc<AtomicUsize>,
    writer: Option<JoinHandle<()>>,
}

impl Bench {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        Store::create(&dir, PASS).unwrap();
        let mut store = Store::unlock(&dir, PASS).unwrap();
        let (events, mut rx) = mpsc::channel(8);
        let states = Arc::new(Mutex::new(Vec::new()));
        let shown = states.clone();
        let quiet = Arc::new(AtomicUsize::new(0));
        let silent = quiet.clone();
        let (requests, inbox) = std::sync::mpsc::channel();
        let mut queue = outbox::Queue::new(inbox, Arc::new(Mutex::new(())));
        let writer = thread::spawn(move || {
            while let Some(event) = rx.blocking_recv() {
                while queue.step(&mut store) {}
                match event {
                    Event::Wake => {}
                    Event::Store(job) => job(&mut store),
                    Event::Quiet(job) => {
                        silent.fetch_add(1, Ordering::SeqCst);
                        job(&mut store);
                    }
                    Event::State(_, state) => shown.lock().unwrap().push(state),
                    _ => unreachable!(),
                }
            }
        });
        Self {
            _tmp: tmp,
            events: Some(events),
            requests,
            states,
            quiet,
            writer: Some(writer),
        }
    }

    fn events(&self) -> mpsc::Sender<Event> {
        self.events.clone().unwrap()
    }

    fn outbox(&self) -> Outbox {
        Outbox {
            requests: self.requests.clone(),
            events: self.events(),
        }
    }

    fn db(&self, account: u64) -> Db {
        Db {
            account,
            events: self.events(),
        }
    }

    fn states(&self) -> Vec<String> {
        self.states.lock().unwrap().clone()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.events = None;
        let ended = self.writer.take().unwrap().join();
        assert!(ended.is_ok() || thread::panicking());
    }
}

fn run<T>(test: impl Future<Output = T>) -> T {
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    runtime.enable_all().build().unwrap().block_on(test)
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

struct Mail {
    key: u32,
    seen: bool,
}

/// One mailbox. `log` holds (state, id, created) for every change since `oldest`.
struct Server {
    mail: BTreeMap<u32, Mail>,
    log: Vec<(u64, u32, bool)>,
    state: u64,
    oldest: u64,
    epoch: u32,
    next: u32,
    keys: u32,
    random: Random,
    /// Others change the mailbox and pages get lost.
    busy: bool,
    /// Expired positions, lost pages, deltas that took more than one page.
    seen: [u32; 3],
    /// What Aether asked to be marked as read, or as unread.
    stored: Vec<bool>,
}

impl Server {
    fn new(seed: u64) -> Self {
        Self {
            mail: BTreeMap::new(),
            log: Vec::new(),
            state: 0,
            oldest: 0,
            epoch: 1,
            next: 1,
            keys: 0,
            random: Random(seed),
            busy: true,
            seen: [0; 3],
            stored: Vec::new(),
        }
    }

    fn touch(&mut self, id: u32, created: bool) {
        self.state += 1;
        self.log.push((self.state, id, created));
    }

    /// Email/changes lists created IDs apart. In IMAP they are the UIDs from the old UIDNEXT on.
    fn created_since(&self, state: u64, id: u32) -> bool {
        self.log
            .iter()
            .any(|&(at, new, created)| at > state && new == id && created)
    }

    fn edit(&mut self) {
        let ids: Vec<u32> = self.mail.keys().copied().collect();
        let kind = self.random.below(5);
        if ids.len() < 2 || kind < 2 && ids.len() < 20 {
            // Sparse identifiers, as in a real mailbox.
            let id = self.next + self.random.below(3) as u32;
            self.next = id + 1;
            self.keys += 1;
            let (key, seen) = (self.keys, false);
            self.mail.insert(id, Mail { key, seen });
            return self.touch(id, true);
        }
        let id = ids[self.random.below(ids.len() as u64) as usize];
        if kind < 4 {
            let mail = self.mail.get_mut(&id).unwrap();
            mail.seen = !mail.seen;
        } else {
            self.mail.remove(&id);
        }
        self.touch(id, false);
    }

    /// Someone else may change the mailbox between any two requests.
    fn race(&mut self) {
        if self.busy && self.random.below(2) == 0 {
            self.edit();
        }
    }

    /// History is lost. For IMAP every UID now names a different message.
    fn forget(&mut self) {
        let old: Vec<Mail> = std::mem::take(&mut self.mail).into_values().rev().collect();
        self.epoch += 1;
        self.next = 1;
        self.state += 1;
        self.oldest = self.state;
        self.log.clear();
        for mail in old {
            self.mail.insert(self.next, mail);
            self.next += 1;
        }
    }

    /// The text is fetched only for a message the client does not have yet.
    fn message(&self, id: u32, text: bool) -> Item {
        let Some(Mail { key, seen }) = self.mail.get(&id) else {
            return Item::Gone;
        };
        let mut marks = Marks::default();
        if *seen {
            marks.flags.insert("$seen".into());
        }
        if text {
            Item::Put(format!("all k{key}"), Envelope::default(), marks)
        } else {
            Item::Mark(marks)
        }
    }
}

type Changes = Vec<(String, Item)>;

/// Email/query and Email/get for scans, Email/changes and Email/get for deltas.
fn jmap_scan(server: &mut Server, state: u64, anchor: Option<u32>) -> Result<Batch, Failure> {
    if state < server.oldest || anchor.is_some_and(|id| !server.mail.contains_key(&id)) {
        return Err(Failure::Expired);
    }
    let after = anchor.map_or(0, |id| id + 1);
    let ids: Vec<_> = server
        .mail
        .range(after..)
        .map(|(&id, _)| (id, true))
        .take(PAGE)
        .collect();
    let coverage = match ids.last() {
        Some((last, _)) if ids.len() == PAGE => Coverage::Part(format!("{state} {last}")),
        _ => Coverage::Full(state.to_string()),
    };
    let changes = jmap_get(server, ids);
    Ok(Batch { coverage, changes })
}

fn jmap_get(server: &mut Server, ids: Vec<(u32, bool)>) -> Changes {
    server.race();
    // notFound is a deletion. Its own entry may be on a later page or never come. JMAP IDs
    // never change, so the epoch stands for the account's identity.
    ids.into_iter()
        .map(|(id, text)| (format!("{}-{id}", server.epoch), server.message(id, text)))
        .collect()
}

fn jmap(server: &mut Server, from: Position<'_>) -> Result<Batch, Failure> {
    let since: u64 = match from {
        Position::Start => {
            let state = server.state;
            server.race();
            return jmap_scan(server, state, None);
        }
        Position::Resume(token) => {
            let n = numbers(token);
            return jmap_scan(server, n[0], Some(n[1] as u32));
        }
        Position::Since(cursor) => cursor.parse().unwrap(),
        Position::Compare { .. } => unreachable!(),
    };
    if since < server.oldest {
        return Err(Failure::Expired);
    }
    let (mut ids, mut state) = (Vec::new(), since);
    for &(at, id, _) in server.log.iter().filter(|(at, ..)| *at > since) {
        if !ids.iter().any(|&(known, _)| known == id) {
            if ids.len() == PAGE {
                break;
            }
            ids.push((id, server.created_since(since, id)));
        }
        state = at;
    }
    let (cursor, more) = (state.to_string(), state < server.state);
    let changes = jmap_get(server, ids);
    let coverage = Coverage::Delta { cursor, more };
    Ok(Batch { coverage, changes })
}

fn numbers(token: &str) -> Vec<u64> {
    token.split(' ').map(|n| n.parse().unwrap()).collect()
}

/// UID windows for scans, SELECT with QRESYNC for deltas. QRESYNC reports have no
/// intermediate modseq, so a long one keeps the old cursor until its last page.
fn imap(
    server: &mut Server,
    rest: &mut Option<(Changes, String)>,
    from: Position<'_>,
) -> Result<Batch, Failure> {
    let scan = match from {
        Position::Start => [server.epoch.into(), server.state, 1, server.next.into()],
        Position::Resume(token) => numbers(token).try_into().unwrap(),
        Position::Compare { .. } => unreachable!(),
        Position::Since(cursor) => {
            let n = numbers(cursor);
            if n[0] != u64::from(server.epoch) {
                return Err(Failure::Expired);
            }
            let (mut report, done) = rest.take().unwrap_or_else(|| {
                let changed = server.log.iter().filter(|(at, ..)| *at > n[1]);
                let mut uids: Vec<u32> = changed.map(|&(_, uid, _)| uid).collect();
                uids.sort_unstable();
                uids.dedup();
                let item = |uid| {
                    let text = server.created_since(n[1], uid);
                    (format!("{}/{uid:010}", n[0]), server.message(uid, text))
                };
                let report = uids.into_iter().map(item).collect();
                (report, format!("{} {}", n[0], server.state))
            });
            // Only a new scan may move a folder to another epoch.
            assert_eq!(numbers(&done)[0], n[0]);
            let changes = report.drain(..PAGE.min(report.len())).collect();
            let more = !report.is_empty();
            let mut next = done;
            if more {
                *rest = Some((report, std::mem::replace(&mut next, cursor.to_owned())));
            }
            let coverage = Coverage::Delta { cursor: next, more };
            return Ok(Batch { coverage, changes });
        }
    };
    server.race();
    let [epoch, modseq, first, end] = scan;
    if epoch != u64::from(server.epoch) {
        return Err(Failure::Expired);
    }
    let stop = end.min(first + PAGE as u64);
    let changes = (first..stop)
        .filter(|uid| server.mail.contains_key(&(*uid as u32)))
        .map(|uid| {
            let id = format!("{epoch}/{uid:010}");
            (id, server.message(uid as u32, true))
        })
        .collect();
    let coverage = if stop < end {
        Coverage::Part(format!("{epoch} {modseq} {stop} {end}"))
    } else {
        Coverage::Full(format!("{epoch} {modseq}"))
    };
    Ok(Batch { coverage, changes })
}

struct Model {
    jmap: bool,
    server: Arc<Mutex<Server>>,
    rest: Option<(Changes, String)>,
}

impl Mailbox for Model {
    async fn folders(&mut self) -> Result<Vec<String>, Failure> {
        Ok(vec!["INBOX".into()])
    }

    async fn page(&mut self, _: &str, from: Position<'_>, _: usize) -> Result<Batch, Failure> {
        let server = &mut *self.server.lock().unwrap_or_else(PoisonError::into_inner);
        // Also between two pages of one report.
        if server.busy && server.random.below(25) == 0 {
            server.forget();
        }
        let batch = if self.jmap {
            jmap(server, from)
        } else {
            imap(server, &mut self.rest, from)
        };
        server.seen[0] += u32::from(matches!(batch, Err(Failure::Expired)));
        if server.busy && server.random.below(6) == 0 {
            // The page arrived, but never reached the store.
            server.seen[1] += 1;
            return Err(Failure::Interrupted);
        }
        if let Ok(batch) = &batch {
            let split = matches!(batch.coverage, Coverage::Delta { more: true, .. });
            server.seen[2] += u32::from(split);
        }
        batch
    }

    async fn write(&mut self, _: &str, _: &Mutation) -> Written {
        unreachable!()
    }

    async fn observe(&mut self, _: &str, _: &str) -> Result<Option<Marks>, Failure> {
        unreachable!()
    }

    fn disconnect(&mut self) {
        self.rest = None;
    }
}

#[test]
fn both_protocol_shapes_converge_on_the_server_after_random_faults() {
    let mut seen = [0; 3];
    let bench = Bench::new();
    for account in 1..=60_u64 {
        let jmap = account % 2 == 0;
        let model = |server, _| Model {
            jmap,
            server,
            rest: None,
        };
        let join = if jmap { '-' } else { '/' };
        converge(&bench, account, join, &mut seen, model);
    }
    // The faults this test exists for did happen.
    println!("expired, lost, split: {seen:?}");
    assert!(seen[0] > 20 && seen[1] > 100 && seen[2] > 50, "{seen:?}");
}

/// Changes a mailbox while an account syncs it, then compares the store with the server.
fn converge<M: Mailbox>(
    bench: &Bench,
    account: u64,
    join: char,
    seen: &mut [u32; 3],
    connect: impl FnOnce(Arc<Mutex<Server>>, Arc<Wishes>) -> M,
) {
    let case = format!("account {account}");
    let server = Server::new(account.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let server = Arc::new(Mutex::new(server));
    let mut dice = Random(account ^ 0x5555);
    let mut urgent = calm();
    let mut mailbox = connect(server.clone(), urgent.wishes.clone());
    let db = bench.db(account);
    run(async {
        for _ in 0..40 {
            match dice.below(20) {
                0 | 1 => server.lock().unwrap().forget(),
                2..=11 => {
                    // Enough at once for reports of several pages.
                    for _ in 0..=dice.below(8) {
                        server.lock().unwrap().edit();
                    }
                }
                _ => match super::round(&db, &mut mailbox, &mut urgent, true, None).await {
                    Ok(_) => {}
                    // A folder may expire twice in a round while others keep changing it.
                    Err(Stop::Server(Failure::Interrupted | Failure::Expired)) => {}
                    Err(stop) => panic!("{case}: {stop:?}"),
                },
            }
        }
        server.lock().unwrap().busy = false;
        // A split report is as old as its first page, so poll once more after it.
        for _ in 0..2 {
            let quiet = super::round(&db, &mut mailbox, &mut urgent, true, None);
            let quiet = timeout(Duration::from_secs(10), quiet).await;
            quiet.expect("no progress").unwrap();
        }
    });

    let server = server.lock().unwrap();
    for (sum, n) in seen.iter_mut().zip(server.seen) {
        *sum += n;
    }
    let mut expected: Vec<_> = server
        .mail
        .iter()
        .map(|(id, mail)| {
            let id = match join {
                '/' => format!("{}/{id:010}", server.epoch),
                _ => format!("{}{join}{id}", server.epoch),
            };
            (id, mail.key, mail.seen)
        })
        .collect();
    expected.sort_unstable();
    let ids: Vec<_> = expected.iter().map(|(id, ..)| id.clone()).collect();
    run(db.ask(move |store| {
        let scope = store.bind(account, "INBOX")?;
        let mut all = store.search(scope, "all")?;
        all.sort_unstable();
        assert_eq!(all, ids, "{case}");
        for (id, key, seen) in expected {
            assert_eq!(
                store.search(scope, &format!("k{key}"))?,
                [id.as_str()],
                "{case}"
            );
            let marks = store.marks(scope, &id)?.unwrap();
            assert_eq!(marks.flags.contains("$seen"), seen, "{case}");
        }
        Ok(())
    }))
    .unwrap();
}

/// Answers from lists, and writes down every call that changes or checks a message.
#[derive(Default)]
struct Script {
    pages: VecDeque<Result<Batch, Failure>>,
    /// `None` never answers.
    writes: VecDeque<Option<Written>>,
    /// Whether the flag is set, or `None` for a message that is gone.
    observed: VecDeque<Result<Option<bool>, Failure>>,
    calls: Arc<Mutex<Vec<String>>>,
}

impl Mailbox for Script {
    async fn folders(&mut self) -> Result<Vec<String>, Failure> {
        Ok(vec!["INBOX".into()])
    }

    async fn page(&mut self, _: &str, from: Position<'_>, _: usize) -> Result<Batch, Failure> {
        if let Some(page) = self.pages.pop_front() {
            self.calls.lock().unwrap().push("page".into());
            return page;
        }
        let coverage = match from {
            Position::Since(cursor) => Coverage::Delta {
                cursor: cursor.into(),
                more: false,
            },
            _ => Coverage::Full("s1".into()),
        };
        let changes = Vec::new();
        Ok(Batch { coverage, changes })
    }

    async fn write(&mut self, _: &str, change: &Mutation) -> Written {
        self.calls
            .lock()
            .unwrap()
            .push(format!("write {}", change.id));
        match self.writes.pop_front().unwrap() {
            Some(written) => written,
            None => std::future::pending().await,
        }
    }

    async fn relocate(&mut self, _: &str, wish: &Move) -> Written {
        let call = format!("move {} {}", wish.id, wish.to.role());
        self.calls.lock().unwrap().push(call);
        self.writes.pop_front().unwrap().unwrap()
    }

    async fn observe(&mut self, _: &str, id: &str) -> Result<Option<Marks>, Failure> {
        self.calls.lock().unwrap().push(format!("read {id}"));
        let set = self.observed.pop_front().unwrap()?;
        Ok(set.map(|set| Marks {
            flags: set.then(|| "$seen".to_owned()).into_iter().collect(),
            ..Marks::default()
        }))
    }

    fn disconnect(&mut self) {}
}

/// Nothing that goes first, and no messages to send.
fn calm() -> Urgent<Smtp> {
    Urgent::new(Arc::default(), None)
}

/// Looks at every folder.
async fn round<M: Mailbox>(db: &Db, mailbox: &mut M) -> Result<String, Stop> {
    let round = super::round(db, mailbox, &mut calm(), true, None).await?;
    Ok(round.state.unwrap())
}

async fn pull<M: Mailbox>(
    db: &Db,
    mailbox: &mut M,
    folder: &str,
    scope: Scope,
) -> Result<bool, Stop> {
    super::pull(db, mailbox, &mut calm(), folder, scope).await
}

/// Queues one change per payload, with IDs from 1.
async fn queue(db: &Db, payloads: &[&'static str]) -> Scope {
    let (account, payloads) = (db.account, payloads.to_vec());
    db.ask(move |store| {
        let scope = store.bind(account, "INBOX")?;
        let base = store.checkpoint(scope)?;
        let base = store.apply(&base, Page::Complete("s1".into()), &[])?;
        for (n, payload) in (1..).zip(payloads) {
            let payload = payload.as_bytes().to_vec();
            store.enqueue(
                &base,
                &Operation {
                    id: [n; 16],
                    payload,
                },
            )?;
        }
        Ok(scope)
    })
    .await
    .unwrap()
}

#[test]
fn what_is_known_about_a_write_decides_what_happens_to_it() {
    use Failure::{Expired, Interrupted, Paused};
    const SET: &str = "+$seen a";
    const CLEAR: &str = "-$seen b";
    let twice = Some(Duration::from_secs(9));
    let uncertain = |reads| Some((1, Some(reads)));
    // Queue, answers to writes and reads, then the calls of two rounds, the first round's
    // result, the head of the queue with the reads spent on it, and what was refused.
    type Case = (
        &'static [&'static str],
        Vec<Option<Written>>,
        Vec<Result<Option<bool>, Failure>>,
        &'static [&'static str],
        Result<&'static str, Stop>,
        Option<(u8, Option<u32>)>,
        &'static [(u8, Refusal)],
    );
    let cases: Vec<Case> = vec![
        (
            &[SET, CLEAR],
            vec![Some(Written::Done), Some(Written::Done)],
            vec![],
            &["write a", "write b"],
            Ok("synced@1"),
            None,
            &[],
        ),
        // A refusal does not hold up the next change.
        (
            &[SET, CLEAR],
            vec![
                Some(Written::Refused(Refusal::Forbidden)),
                Some(Written::Done),
            ],
            vec![],
            &["write a", "write b"],
            Ok("synced@1,refused-1"),
            None,
            &[(1, Refusal::Forbidden)],
        ),
        // Not sent, so sent again. The order stays.
        (
            &[SET, CLEAR],
            vec![
                Some(Written::NotSent(Interrupted)),
                Some(Written::Done),
                Some(Written::Done),
            ],
            vec![],
            &["write a", "write a", "write b"],
            Err(Stop::Server(Interrupted)),
            None,
            &[],
        ),
        // The position is void, so the folder is scanned again. Both messages are gone.
        (
            &[SET, CLEAR],
            vec![Some(Written::NotSent(Expired))],
            vec![],
            &["write a"],
            Ok("synced@3,refused-2"),
            None,
            &[(1, Refusal::Gone), (2, Refusal::Gone)],
        ),
        // Unknown, then found done.
        (
            &[CLEAR, SET],
            vec![Some(Written::Unknown), Some(Written::Done)],
            vec![Ok(Some(false))],
            &["write b", "read b", "write a"],
            Ok("synced@1"),
            None,
            &[],
        ),
        // Unknown to the end. It is not sent again, and the next change goes on.
        (
            &[SET, CLEAR],
            vec![Some(Written::Unknown), Some(Written::Done)],
            vec![Ok(Some(false)), Err(Expired), Ok(Some(false))],
            &["write a", "read a", "read a", "read a", "write b"],
            Ok("synced@1,refused-1"),
            None,
            &[(1, Refusal::Unconfirmed)],
        ),
        // A round spends one check at most on a server that does not answer.
        (
            &[SET, CLEAR],
            vec![Some(Written::Unknown)],
            vec![Err(Interrupted), Err(Expired), Err(Paused(None))],
            &["write a", "read a", "read a", "read a"],
            Err(Stop::Server(Interrupted)),
            uncertain(3),
            &[],
        ),
        (
            &[SET],
            vec![Some(Written::Unknown)],
            vec![Ok(None)],
            &["write a", "read a"],
            Ok("synced@1,refused-1"),
            None,
            &[(1, Refusal::Gone)],
        ),
        // A pause during a check ends the round. That read is spent.
        (
            &[SET],
            vec![Some(Written::Unknown)],
            vec![Err(Paused(twice)), Ok(Some(true))],
            &["write a", "read a", "read a"],
            Err(Stop::Server(Paused(twice))),
            None,
            &[],
        ),
        // A move is over once the message is not there any more.
        (
            &[">trash a", CLEAR],
            vec![Some(Written::Unknown), Some(Written::Done)],
            vec![Ok(Some(true)), Ok(None)],
            &["move a trash", "read a", "read a", "write b"],
            Ok("synced@1"),
            None,
            &[],
        ),
        // The server may still be working on the first one, so there is no second.
        (
            &[">archive a", CLEAR],
            vec![Some(Written::Unknown), Some(Written::Done)],
            vec![Ok(Some(true)), Ok(Some(true)), Ok(Some(true))],
            &["move a archive", "read a", "read a", "read a", "write b"],
            Ok("synced@1,refused-1"),
            None,
            &[(1, Refusal::Unconfirmed)],
        ),
        (
            &["*$seen a", "+$seen", "+ a", SET],
            vec![Some(Written::Done)],
            vec![],
            &["write a"],
            Ok("synced@1,refused-3"),
            None,
            &[
                (1, Refusal::Unsupported),
                (2, Refusal::Unsupported),
                (3, Refusal::Unsupported),
            ],
        ),
    ];
    let bench = Bench::new();
    for (account, case) in (1..).zip(cases) {
        let (payloads, writes, observed, calls, first, head, refused) = case;
        let mut script = Script {
            writes: writes.into(),
            observed: observed.into(),
            ..Script::default()
        };
        let db = bench.db(account);
        run(async {
            let scope = queue(&db, payloads).await;
            let result = round(&db, &mut script).await;
            assert_eq!(result, first.map(str::to_owned), "{account}");
            let _ = round(&db, &mut script).await;
            assert_eq!(*script.calls.lock().unwrap(), calls, "{account}");
            let left = db.ask(move |store| {
                let head = store.outstanding(scope)?.map(|(op, state)| {
                    let reads = match state {
                        OperationState::Uncertain { reads, .. } => Some(reads),
                        _ => None,
                    };
                    (op.id[0], reads)
                });
                let refused = store.refused(scope)?;
                let refused: Vec<_> = refused.iter().map(|(op, why)| (op.id[0], *why)).collect();
                Ok((head, refused))
            });
            assert_eq!(left.await.unwrap(), (head, refused.to_vec()), "{account}");
        });
    }
}

/// The message of the queued changes, unread.
fn put(id: &str) -> (String, Item) {
    let item = Item::Put("text".into(), Envelope::default(), Marks::default());
    (id.to_owned(), item)
}

#[test]
fn a_queued_change_resumes_in_the_round_that_rebuilds_its_folder() {
    let bench = Bench::new();
    for (account, sent) in [(1, true), (2, false)] {
        let db = bench.db(account);
        let expired = || Written::NotSent(Failure::Expired);
        let mut script = Script {
            pages: [
                page(Coverage::Part("p1".into()), vec![put("a")]),
                page(Coverage::Full("s2".into()), vec![put("b")]),
                page(
                    Coverage::Delta {
                        cursor: "s2".into(),
                        more: false,
                    },
                    vec![],
                ),
            ]
            .into(),
            writes: [
                Some(expired()),
                Some(if sent { Written::Done } else { expired() }),
            ]
            .into(),
            ..Script::default()
        };
        run(async {
            let scope = queue(&db, &["+$seen a"]).await;
            let result = round(&db, &mut script).await;
            assert_eq!(
                *script.calls.lock().unwrap(),
                ["write a", "page", "page", "page", "write a"]
            );
            let (head, seen) = db
                .ask(move |store| {
                    let head = store.outstanding(scope)?.map(|(_, state)| state);
                    let seen = store.marks(scope, "a")?.unwrap().flags.contains("$seen");
                    Ok((head, seen))
                })
                .await
                .unwrap();
            if sent {
                assert_eq!(result, Ok("synced@4".into()));
                assert_eq!((head, seen), (None, true));
            } else {
                assert_eq!(result, Err(Stop::Server(Failure::Expired)));
                assert_eq!((head, seen), (Some(OperationState::Blocked), false));
            }
        });
    }
}

type Bodies = Result<Vec<(String, Body)>, Failure>;

/// Has only texts to give, and writes down what it is asked for.
struct Shelf<F> {
    give: F,
    calls: Arc<Mutex<Vec<String>>>,
}

impl<F: FnMut(&[String]) -> Bodies + Send + 'static> Mailbox for Shelf<F> {
    async fn folders(&mut self) -> Result<Vec<String>, Failure> {
        Ok(vec!["INBOX".into()])
    }

    async fn page(&mut self, _: &str, _: Position<'_>, _: usize) -> Result<Batch, Failure> {
        let cursor = "s".into();
        page(
            Coverage::Delta {
                cursor,
                more: false,
            },
            Vec::new(),
        )
    }

    async fn write(&mut self, _: &str, change: &Mutation) -> Written {
        self.calls
            .lock()
            .unwrap()
            .push(format!("write {}", change.id));
        Written::Done
    }

    async fn observe(&mut self, _: &str, _: &str) -> Result<Option<Marks>, Failure> {
        unreachable!()
    }

    /// The connection breaks at the second piece the first time.
    async fn piece(
        &mut self,
        folder: &str,
        id: &str,
        part: &str,
        from: u64,
    ) -> Result<Option<Piece>, Failure> {
        sleep(Duration::from_millis(20)).await;
        let call = format!("piece {folder} {id} {part} {from}");
        let mut calls = self.calls.lock().unwrap();
        let known = calls.contains(&call);
        calls.push(call);
        match from {
            1 if !known => Err(Failure::Interrupted),
            _ => Ok(Some(Piece {
                bytes: vec![b'0' + from as u8],
                next: (from < 3).then_some(from + 1),
                damaged: false,
            })),
        }
    }

    async fn bodies(&mut self, _: &str, ids: &[String], limit: u32) -> Bodies {
        sleep(Duration::from_millis(20)).await;
        let open = if limit == TEXT_BYTES { "" } else { "open " };
        self.calls
            .lock()
            .unwrap()
            .push(format!("{open}{}", ids.join(" ")));
        (self.give)(ids)
    }

    fn disconnect(&mut self) {}
}

fn body(id: &String) -> (String, Body) {
    let mail = format!("Subject: s\r\n\r\ntext of {id}");
    (id.clone(), Body::Raw(mail.into(), false))
}

/// Lists the messages `m01` to `count`, the last one newest.
async fn list(db: &Db, count: i64) -> Scope {
    let account = db.account;
    let fill = move |store: &mut Store| {
        let scope = store.bind(account, "INBOX")?;
        let base = store.checkpoint(scope)?;
        let mail: Vec<_> = (1..=count)
            .map(|received| {
                let envelope = Envelope {
                    received,
                    ..Envelope::default()
                };
                (format!("m{received:02}"), envelope)
            })
            .collect();
        let put: Vec<_> = mail
            .iter()
            .map(|(id, envelope)| Change::Put {
                id,
                body: "",
                envelope,
                marks: &NOTHING,
            })
            .collect();
        store.apply(&base, Page::Complete("s".into()), &put)?;
        Ok(scope)
    };
    db.ask(fill).await.unwrap()
}

static NOTHING: Marks = Marks {
    flags: BTreeSet::new(),
    mailboxes: BTreeSet::new(),
};

/// Fetches until a folder with this many messages is done. Returns how often that failed, and the
/// messages without a text.
async fn fetch_all(
    db: &Db,
    count: i64,
    mailbox: &mut impl Mailbox,
    texts: &mut Texts,
) -> (u32, Vec<String>) {
    let scope = list(db, count).await;
    texts.folders = [("INBOX".to_owned(), scope)].into();
    let mut failures = 0;
    while !texts.folders.is_empty() {
        match fetch(db, mailbox, texts).await {
            Ok(()) => {}
            Err(Stop::Server(_)) => failures += 1,
            Err(stop) => panic!("{stop:?}"),
        }
    }
    let left = db.ask(move |store| store.textless(scope, 99)).await;
    (failures, left.unwrap())
}

#[test]
fn texts_come_newest_first_and_one_bad_message_stops_nothing() {
    let bench = Bench::new();
    for (account, failure) in [(1, Failure::Protocol), (2, Failure::Interrupted)] {
        let db = bench.db(account);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let interrupts = failure == Failure::Interrupted;
        let give = move |ids: &[String]| match ids.iter().any(|id| id == "m13") {
            true if interrupts => Err(Failure::Interrupted),
            true => Err(Failure::Protocol),
            // One is gone, and nothing is said about it.
            false => Ok(ids.iter().filter(|id| *id != "m02").map(body).collect()),
        };
        let mut shelf = Shelf {
            give,
            calls: calls.clone(),
        };
        let mut texts = Texts::default();
        run(async {
            let (failures, left) = fetch_all(&db, 20, &mut shelf, &mut texts).await;
            assert_eq!(failures, TRIES);
            assert_eq!(left, ["m13"]);
            let span = |a: u32, b: u32| {
                let ids = (b..=a).rev().map(|n| format!("m{n:02}"));
                ids.collect::<Vec<_>>().join(" ")
            };
            let mut expected = vec![span(20, 13)];
            expected.extend((14..=20).rev().map(|n| span(n, n)));
            expected.extend((1..TRIES).map(|_| span(13, 13)));
            expected.extend([span(12, 5), span(4, 1)]);
            assert_eq!(*calls.lock().unwrap(), expected);
            // Not again, not even in the next round.
            texts.folders = [("INBOX".to_owned(), Scope { account, id: 1 })].into();
            fetch(&db, &mut shelf, &mut texts).await.unwrap();
            assert!(texts.folders.is_empty());
            assert_eq!(calls.lock().unwrap().len(), expected.len());
            let find = move |store: &mut Store| {
                let scope = store.bind(account, "INBOX")?;
                Ok([store.search(scope, "text")?, store.search(scope, "m02")?])
            };
            let [found, gone] = db.ask(find).await.unwrap();
            assert_eq!((found.len(), gone.len()), (18, 0));
        });
    }
}

#[test]
fn a_server_that_gives_no_text_is_left_alone() {
    let bench = Bench::new();
    for (account, failure, most) in [
        (1, Failure::Protocol, 70),
        (2, Failure::Expired, 1),
        (3, Failure::AccessLost, 1),
    ] {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let give = move |_: &[String]| match most {
            70 => Err(Failure::Protocol),
            _ if account == 2 => Err(Failure::Expired),
            _ => Err(Failure::AccessLost),
        };
        let mut shelf = Shelf {
            give,
            calls: calls.clone(),
        };
        let mut texts = Texts::default();
        let (_, left) = run(fetch_all(&bench.db(account), 40, &mut shelf, &mut texts));
        // Nothing is given up for good.
        assert_eq!(left.len(), 40, "{failure:?}");
        let calls = calls.lock().unwrap().len();
        assert!((1..=most).contains(&calls), "{failure:?} {calls}");
    }
}

#[test]
fn a_change_goes_before_the_remaining_texts() {
    let bench = Bench::new();
    let (db, events) = (bench.db(1), bench.events());
    let calls = Arc::new(Mutex::new(Vec::new()));
    let shelf = Shelf {
        give: |ids: &[String]| Ok(ids.iter().map(body).collect()),
        calls: calls.clone(),
    };
    let queued = Arc::<Wishes>::default();
    run(async {
        let scope = list(&db, 90).await;
        let task = sync(1, shelf, events, queued.clone(), None::<(Smtp, Outbox)>);
        let task = tokio::spawn(task);
        while calls.lock().unwrap().is_empty() {
            sleep(Duration::from_millis(1)).await;
        }
        let star = Mutation {
            id: "m01".into(),
            flag: "$flagged".into(),
            on: true,
        };
        db.ask(move |store| store.set_flag(scope, &star))
            .await
            .unwrap();
        queued.change();
        let done = async {
            while !db
                .ask(move |store| store.textless(scope, 1))
                .await
                .unwrap()
                .is_empty()
            {
                sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(POLL / 2, done).await.expect("no progress");
        task.abort();
    });
    let calls = calls.lock().unwrap();
    let place = calls.iter().position(|call| call == "write m01").unwrap();
    assert!(place <= 3 && calls.len() == 13, "{calls:?}");
}

#[test]
fn a_file_takes_turns_with_changes_and_texts() {
    let bench = Bench::new();
    let (db, events) = (bench.db(1), bench.events());
    let calls = Arc::new(Mutex::new(Vec::new()));
    let shelf = Shelf {
        give: |ids: &[String]| Ok(ids.iter().map(body).collect()),
        calls: calls.clone(),
    };
    let wishes = Arc::<Wishes>::default();
    let (bell, mut rung) = UnixStream::pair().unwrap();
    let ask = |scope, from| {
        let (answer, answered) = oneshot::channel();
        wishes.want(Want {
            scope,
            id: "m01".into(),
            piece: Some(("p".into(), from)),
            answer,
            taken: Arc::default(),
            bell: Bell(bell.try_clone().unwrap()),
        });
        answered
    };
    run(async {
        let scope = list(&db, 90).await;
        // Nobody waits for this one any more.
        drop(ask(scope, 9));
        let task = sync(1, shelf, events, wishes.clone(), None::<(Smtp, Outbox)>);
        let task = tokio::spawn(task);
        let (mut from, mut file, mut broken) = (0, Vec::new(), 0);
        loop {
            if from == 2 {
                let star = Mutation {
                    id: "m02".into(),
                    flag: "$flagged".into(),
                    on: true,
                };
                let star = move |store: &mut Store| store.set_flag(scope, &star);
                db.ask(star).await.unwrap();
                wishes.change();
            }
            let given = timeout(POLL / 2, ask(scope, from)).await;
            match given.expect("no progress").unwrap() {
                Ok(Some(Found::Piece(piece))) => {
                    file.extend(piece.bytes);
                    match piece.next {
                        Some(next) => from = next,
                        None => break,
                    }
                }
                Err(Failure::Interrupted) => broken += 1,
                other => panic!("{other:?}"),
            }
        }
        assert_eq!((&*file, broken), (&b"0123"[..], 1));
        // Another account's folder, or one that is gone.
        let other = Scope { account: 2, id: 1 };
        assert_eq!(ask(other, 0).await, Ok(Ok(None)));
        task.abort();
    });
    drop(bell);
    let mut rings = Vec::new();
    wishes.take_wanted();
    std::io::Read::read_to_end(&mut rung, &mut rings).unwrap();
    assert_eq!(rings.len(), 7);
    let calls = calls.lock().unwrap();
    let place = |call: &str| calls.iter().position(|other| other == call).unwrap();
    assert!(
        place("write m02") < place("piece INBOX m01 p 2"),
        "{calls:?}"
    );
    let pieces = calls.iter().filter(|call| call.starts_with("piece"));
    assert_eq!(pieces.count(), 5);
    // The texts went on meanwhile.
    let texts = |call: &&String| call.starts_with('m');
    let between = &calls[place("piece INBOX m01 p 0")..place("piece INBOX m01 p 3")];
    assert!(between.iter().any(|call| texts(&call)), "{calls:?}");
}

#[test]
fn an_opened_message_goes_first_and_the_window_is_told() {
    let bench = Bench::new();
    let (db, events) = (bench.db(1), bench.events());
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut failures = 0;
    let shelf = Shelf {
        give: move |ids: &[String]| {
            // The server fails at one of them, first by hanging up.
            if ids.iter().any(|id| id == "m03") {
                failures += 1;
                return Err(match failures {
                    1 => Failure::Interrupted,
                    _ => Failure::Protocol,
                });
            }
            let body = |id: &String| (id.clone(), Body::Raw(format!("\r\n{id}").into(), true));
            Ok(ids.iter().map(body).collect())
        },
        calls: calls.clone(),
    };
    let wishes = Arc::<Wishes>::default();
    run(async {
        let scope = list(&db, 90).await;
        let task = sync(1, shelf, events, wishes.clone(), None::<(Smtp, Outbox)>);
        let task = tokio::spawn(task);
        let made = |least: usize| {
            let calls = calls.clone();
            async move {
                while calls.lock().unwrap().len() < least {
                    sleep(Duration::from_millis(1)).await;
                }
            }
        };
        made(1).await;
        for id in ["m01", "m02", "m02", "zz"] {
            wishes.open(scope, id.into());
        }
        made(4).await;
        // As much as possible of it was fetched already.
        wishes.open(scope, "m01".into());
        wishes.open(scope, "m03".into());
        let done = async {
            let failed = |calls: &[String]| calls.iter().filter(|c| *c == "open m03").count();
            while failed(&calls.lock().unwrap()) < TRIES as usize {
                sleep(Duration::from_millis(5)).await;
            }
            while !db
                .ask(move |store| store.textless(scope, 2))
                .await
                .is_ok_and(|left| left == ["m03"])
            {
                sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(POLL / 2, done).await.expect("no progress");
        task.abort();
    });
    let calls = calls.lock().unwrap();
    let opened: Vec<_> = calls
        .iter()
        .filter(|call| call.starts_with("open"))
        .collect();
    let place = |call: &str| calls.iter().position(|other| other == call).unwrap();
    // The last one that was opened comes first.
    assert_eq!(place("open m02") + 1, place("open m01"), "{calls:?}");
    assert!(place("open m01") <= 3, "{calls:?}");
    assert_eq!(opened.len(), 2 + TRIES as usize, "{calls:?}");
    // Nobody sees the others.
    assert_eq!(
        bench.quiet.load(Ordering::SeqCst),
        calls.len() - opened.len()
    );
}

#[test]
fn a_move_waits_until_it_may_be_sent() {
    let bench = Bench::new();
    let (db, events) = (bench.db(1), bench.events());
    let move_to_archive = |id: &str, wait| {
        let (wish, until) = (id.to_owned(), since_1970() + wait);
        db.ask(move |store| {
            let scope = store.bind(1, "INBOX")?;
            let to = Goal::Archive;
            store.set_move(scope, &Move { id: wish, to }, until)
        })
    };
    let all = ["a", "b", "c"].map(put).into();
    let mut script = Script {
        pages: [page(Coverage::Full("s1".into()), all)].into(),
        writes: [Some(Written::Done), Some(Written::Done)].into(),
        ..Script::default()
    };
    let calls = script.calls.clone();
    let sent = || -> Vec<String> {
        let calls = calls.lock().unwrap();
        calls.iter().filter(|c| *c != "page").cloned().collect()
    };
    let queued = Arc::<Wishes>::default();
    let took = run(async {
        round(&db, &mut script).await.unwrap();
        assert_eq!(
            move_to_archive("a", HOLD).await,
            Ok(aether_storage::Asked::Stored)
        );
        let mut urgent = calm();
        super::round(&db, &mut script, &mut urgent, false, None)
            .await
            .unwrap();
        let held = urgent.held.unwrap() - Instant::now();
        assert!(
            (HOLD / 2..=HOLD).contains(&held) && !urgent.soon,
            "{held:?}"
        );
        let undo = |store: &mut Store| {
            let scope = store.bind(1, "INBOX")?;
            store.take_back(scope, "a")
        };
        assert_eq!(db.ask(undo).await, Ok(true));
        super::round(&db, &mut script, &mut urgent, false, None)
            .await
            .unwrap();
        assert_eq!((urgent.held, urgent.soon), (None, false));
        assert!(sent().is_empty());
        // The clock was set back since.
        move_to_archive("a", HOLD * 9).await.unwrap();
        super::round(&db, &mut script, &mut urgent, false, None)
            .await
            .unwrap();
        assert_eq!((urgent.held, urgent.soon), (None, true));
        assert_eq!(sent(), ["move a archive"]);

        // The task wakes up for it. Only prepared pages are counted.
        let same = || Coverage::Delta {
            cursor: "s1".into(),
            more: false,
        };
        script.pages = (0..9).map(|_| page(same(), Vec::new())).collect();
        let task = sync(1, script, events, queued.clone(), None::<(Smtp, Outbox)>);
        let task = tokio::spawn(task);
        while !bench
            .states()
            .iter()
            .any(|state| state.starts_with("synced"))
        {
            sleep(Duration::from_millis(5)).await;
        }
        let start = Instant::now();
        move_to_archive("b", SETTLE * 2).await.unwrap();
        queued.change();
        while sent().len() < 2 {
            sleep(Duration::from_millis(5)).await;
        }
        let took = start.elapsed();
        // Then it looks at every folder, because the message is in another one now.
        let pages = || {
            let calls = calls.lock().unwrap();
            let after = calls.iter().skip_while(|call| *call != "move b archive");
            after.filter(|call| *call == "page").count()
        };
        let looked = async {
            while pages() < 2 {
                sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(POLL / 2, looked).await.expect("it waits");
        task.abort();
        took
    });
    assert!((SETTLE * 19 / 10..POLL / 2).contains(&took), "{took:?}");
}

#[test]
fn a_mailbox_without_a_role_is_known_by_its_name() {
    // The name at the top level or none, the role from the server, and the role it gets.
    type Case = &'static [(
        Option<&'static str>,
        Option<&'static str>,
        Option<&'static str>,
    )];
    let cases: [Case; 4] = [
        &[
            (Some("INBOX"), Some("inbox"), Some("inbox")),
            (Some("ARCHIVES"), None, Some("archive")),
            (Some("Trash"), None, Some("trash")),
            (Some("Work"), None, None),
            (None, None, None),
        ],
        // The server knows better.
        &[
            (Some("Deleted Messages"), Some("trash"), Some("trash")),
            (Some("Trash"), None, None),
        ],
        &[(Some("Archive"), Some("junk"), Some("junk"))],
        // It is not clear which one, so a move is refused.
        &[
            (Some("Archive"), None, Some("archive")),
            (Some("archives"), None, Some("archive")),
        ],
    ];
    for case in cases {
        let found = case.iter().map(|(name, role, _)| {
            let place = Place {
                remote: String::new(),
                name: "any".into(),
                role: role.map(str::to_owned),
            };
            (name.map(str::to_owned), place)
        });
        let places = recognize(found.collect());
        let roles: Vec<_> = places.iter().map(|place| place.role.as_deref()).collect();
        let expected: Vec<_> = case.iter().map(|(_, _, role)| *role).collect();
        assert_eq!(roles, expected);
        let archives = roles.iter().filter(|r| **r == Some("archive")).count();
        assert_eq!(target(&places, Goal::Archive).is_err(), archives > 1);
        let trash = roles.contains(&Some("trash"));
        assert_eq!(target(&places, Goal::Trash).is_ok(), trash);
    }
    assert!(NAMES[0].1.contains(&&*ARCHIVE.to_ascii_lowercase()));
}

/// The user's request arrives on the storage thread after the look at the queue and before the
/// change is claimed.
#[test]
fn what_is_taken_back_at_the_last_moment_is_not_sent() {
    type Step = fn(&mut Store, Scope) -> aether_storage::Result<bool>;
    fn star(store: &mut Store, scope: Scope, on: bool) -> aether_storage::Result<bool> {
        let (id, flag) = ("a".into(), "$flagged".into());
        store.set_flag(scope, &Mutation { id, flag, on })
    }
    let delete: Step = |store, scope| {
        let (id, to) = ("a".into(), Goal::Nowhere);
        // Its ten seconds are over.
        let asked = store.set_move(scope, &Move { id, to }, Duration::from_millis(1))?;
        Ok(asked == aether_storage::Asked::Stored)
    };
    let cases: [(Step, Step, &[&str]); 3] = [
        (delete, |store, scope| store.take_back(scope, "a"), &[]),
        (
            |store, scope| star(store, scope, true),
            |store, scope| star(store, scope, false),
            &[],
        ),
        // Without a change in between it is sent.
        (delete, |_, _| Ok(true), &["move a nowhere"]),
    ];
    for (ask, then, expected) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        Store::create(&dir, PASS).unwrap();
        let mut store = Store::unlock(&dir, PASS).unwrap();
        let scope = store.bind(1, "Trash").unwrap();
        let trash = Place {
            remote: String::new(),
            name: "Trash".into(),
            role: Some("trash".into()),
        };
        store.describe(scope, &[trash]).unwrap();
        let base = store.checkpoint(scope).unwrap();
        let mail = Change::Put {
            id: "a",
            body: "text",
            envelope: &Envelope::default(),
            marks: &Marks::default(),
        };
        store
            .apply(&base, Page::Complete("s1".into()), &[mail])
            .unwrap();
        assert_eq!(ask(&mut store, scope), Ok(true));
        let (events, mut rx) = mpsc::channel(8);
        let writer = thread::spawn(move || {
            let mut step = 0;
            while let Some(Event::Store(job) | Event::Quiet(job)) = rx.blocking_recv() {
                if step == 1 {
                    assert_eq!(then(&mut store, scope), Ok(true));
                }
                step += 1;
                job(&mut store);
            }
            store.outstanding(scope).unwrap().is_none()
        });
        let mut script = Script {
            writes: [Some(Written::Done)].into(),
            ..Script::default()
        };
        let calls = script.calls.clone();
        let db = Db { account: 1, events };
        let moved = run(push(&db, &mut script, "Trash", scope, false));
        assert_eq!(moved, Ok(!expected.is_empty()));
        assert_eq!(*calls.lock().unwrap(), expected);
        drop(db);
        assert!(writer.join().unwrap());
    }
}

/// As when the user of an account at Gmail chooses another language.
#[test]
fn a_mailbox_that_is_not_listed_any_more_loses_its_role() {
    /// The folders, each with its mailboxes by their names there and what they are for.
    struct Renamed(Vec<(&'static str, Vec<(&'static str, &'static str)>)>);
    impl Mailbox for Renamed {
        async fn folders(&mut self) -> Result<Vec<String>, Failure> {
            Ok(self.0.iter().map(|(folder, _)| (*folder).into()).collect())
        }
        async fn mailboxes(&mut self, folder: &str) -> Result<Vec<Place>, Failure> {
            let found = self.0.iter().find(|(name, _)| *name == folder).unwrap();
            let place = |(remote, role): &(&str, &str)| Place {
                remote: (*remote).into(),
                name: format!("{folder}{remote}"),
                role: Some((*role).into()),
            };
            Ok(found.1.iter().map(place).collect())
        }
        async fn page(
            &mut self,
            folder: &str,
            from: Position<'_>,
            limit: usize,
        ) -> Result<Batch, Failure> {
            match (folder, from) {
                ("INBOX", Position::Start) => page(Coverage::Full("s1".into()), vec![put("a")]),
                _ => Script::default().page(folder, from, limit).await,
            }
        }
        async fn write(&mut self, _: &str, _: &Mutation) -> Written {
            unreachable!()
        }
        async fn observe(&mut self, _: &str, _: &str) -> Result<Option<Marks>, Failure> {
            unreachable!()
        }
        fn disconnect(&mut self) {}
    }
    /// Whether a mail in the inbox can be moved to the trash.
    async fn deletes(db: &Db) -> Result<bool, Stop> {
        let account = db.account;
        db.ask(move |store| {
            let scope = store.bind(account, "INBOX")?;
            let (id, to) = ("a".into(), Goal::Trash);
            let asked = store.set_move(scope, &Move { id, to }, since_1970() + HOLD)?;
            store.take_back(scope, "a")?;
            Ok(asked == aether_storage::Asked::Stored)
        })
        .await
    }
    let bench = Bench::new();
    // As with IMAP, where each folder is a mailbox, and as with JMAP, where one folder has several.
    let imap = |trash, spam| {
        let own = |role| vec![("", role)];
        vec![
            ("INBOX", own("inbox")),
            (trash, own("trash")),
            (spam, own("junk")),
        ]
    };
    let jmap = |trash, spam| {
        vec![(
            "INBOX",
            vec![("i", "inbox"), (trash, "trash"), (spam, "junk")],
        )]
    };
    for (account, before, after) in [
        (1, imap("Trash", "Spam"), imap("Papierkorb", "Werbung")),
        (2, jmap("t1", "s1"), jmap("t2", "s2")),
    ] {
        let db = bench.db(account);
        run(async {
            round(&db, &mut Renamed(before)).await.unwrap();
            assert_eq!(deletes(&db).await, Ok(true), "{account}");
            let mut server = Renamed(after);
            round(&db, &mut server).await.unwrap();
            assert_eq!(deletes(&db).await, Ok(true), "{account}");
            // The adapter does not always say again what there is.
            server.0.iter_mut().for_each(|(_, inside)| inside.clear());
            let writes = db.ask(|store| Ok(store.writes())).await.unwrap();
            round(&db, &mut server).await.unwrap();
            assert_eq!(deletes(&db).await, Ok(true), "{account}");
            // One for the wish and one for taking it back.
            let now = db.ask(|store| Ok(store.writes())).await.unwrap();
            assert_eq!(now - writes, 2, "{account}");
        });
    }
}

#[test]
fn a_round_for_a_change_leaves_the_other_folders_alone() {
    /// Two folders, and which of them were read.
    struct Two(Vec<String>);
    impl Mailbox for Two {
        async fn folders(&mut self) -> Result<Vec<String>, Failure> {
            Ok(vec!["INBOX".into(), "Other".into()])
        }
        async fn page(
            &mut self,
            folder: &str,
            from: Position<'_>,
            limit: usize,
        ) -> Result<Batch, Failure> {
            self.0.push(folder.into());
            Script::default().page(folder, from, limit).await
        }
        async fn write(&mut self, _: &str, _: &Mutation) -> Written {
            Written::Done
        }
        async fn observe(&mut self, _: &str, _: &str) -> Result<Option<Marks>, Failure> {
            unreachable!()
        }
        fn disconnect(&mut self) {}
    }
    let bench = Bench::new();
    let db = bench.db(1);
    let mut two = Two(Vec::new());
    run(async {
        queue(&db, &["+$seen a"]).await;
        assert!(
            super::round(&db, &mut two, &mut calm(), false, None)
                .await
                .unwrap()
                .state
                .is_none()
        );
        assert_eq!(two.0, ["INBOX"]);
        assert!(
            super::round(&db, &mut two, &mut calm(), false, None)
                .await
                .unwrap()
                .state
                .is_none()
        );
        assert_eq!(two.0, ["INBOX"]);
        assert!(
            super::round(&db, &mut two, &mut calm(), true, None)
                .await
                .unwrap()
                .state
                .is_some()
        );
        assert!(two.0.contains(&"Other".to_owned()));
    });
}

#[test]
fn a_sent_message_gets_its_copy_soon_and_once() {
    type Copies = Arc<Mutex<Vec<(Vec<u8>, bool)>>>;
    /// Loses the connection at the first copy.
    struct Filing(Copies);
    impl Mailbox for Filing {
        async fn folders(&mut self) -> Result<Vec<String>, Failure> {
            Ok(vec!["INBOX".into()])
        }
        async fn page(
            &mut self,
            folder: &str,
            from: Position<'_>,
            limit: usize,
        ) -> Result<Batch, Failure> {
            Script::default().page(folder, from, limit).await
        }
        async fn write(&mut self, _: &str, _: &Mutation) -> Written {
            unreachable!()
        }
        async fn observe(&mut self, _: &str, _: &str) -> Result<Option<Marks>, Failure> {
            unreachable!()
        }
        async fn keep(&mut self, message: &[u8], again: bool) -> Result<bool, Failure> {
            let mut kept = self.0.lock().unwrap();
            kept.push((message.into(), again));
            match kept.len() {
                1 => Err(Failure::Interrupted),
                _ => Ok(true),
            }
        }
        fn disconnect(&mut self) {}
    }
    struct Accepting;
    impl Transport for Accepting {
        type Data = ();
        async fn open(&mut self, attempt: &aether_storage::Attempt) -> outbox::Opened<()> {
            let ok = |to: &String| (to.clone(), OK);
            outbox::Opened::Ready((), attempt.recipients.iter().map(ok).collect())
        }
        async fn content(&mut self, (): (), _: &[u8]) -> Option<aether_storage::Reply> {
            Some(OK)
        }
    }
    const OK: aether_storage::Reply = aether_storage::Reply {
        code: 250,
        enhanced: None,
    };
    let bench = Bench::new();
    let db = bench.db(1);
    let kept = Copies::default();
    let wishes = Arc::<Wishes>::default();
    run(async {
        let mailbox = Filing(kept.clone());
        let none = None::<(Smtp, Outbox)>;
        let syncing = tokio::spawn(sync(1, mailbox, bench.events(), wishes.clone(), none));
        while !bench.states().iter().any(|s| s.starts_with("synced")) {
            sleep(Duration::from_millis(5)).await;
        }
        let write = |store: &mut Store| {
            let draft = aether_storage::Draft {
                account: 1,
                ..Default::default()
            };
            let kept = store.save_draft(None, &draft, 0)?;
            let out = aether_storage::Outgoing {
                id: [1; 16],
                sender: "me@example.test",
                recipients: &["a@example.test"],
                message: b"synthetic",
            };
            store.send_draft(kept, &out, true, since_1970().as_secs() + 2)
        };
        assert!(db.ask(write).await.unwrap());
        // It is held, and the task knows for how long.
        let step = outbox::send_one(1, &mut Accepting, &bench.outbox()).await;
        let Step::Idle(Some(left)) = step else {
            panic!("it was not held");
        };
        assert!((1..=2).contains(&left.as_secs()), "{left:?}");
        let sending = outbox::submit(1, Accepting, bench.outbox(), wishes.clone());
        let sending = tokio::spawn(sending);
        let start = Instant::now();
        // Far sooner than the next look at the account.
        while kept.lock().unwrap().len() < 2 {
            assert!(start.elapsed() < POLL / 3);
            sleep(Duration::from_millis(5)).await;
        }
        sleep(SETTLE * 2).await;
        sending.abort();
        syncing.abort();
        let departing = db.ask(|store| store.claim_copy(1)).await.unwrap();
        assert!(departing.is_none());
    });
    let copy = |again| (b"synthetic".to_vec(), again);
    assert_eq!(*kept.lock().unwrap(), [copy(false), copy(true)]);
}

#[test]
fn a_lock_during_a_write_leaves_only_checks() {
    let bench = Bench::new();
    let db = bench.db(1);
    let mut script = Script {
        writes: [None].into(),
        observed: [Ok(Some(true))].into(),
        ..Script::default()
    };
    run(async {
        queue(&db, &["+$seen a"]).await;
        let calls = script.calls.clone();
        let locked = timeout(Duration::from_millis(500), round(&db, &mut script));
        assert!(locked.await.is_err());
        assert_eq!(*calls.lock().unwrap(), ["write a"]);
        // The round was dropped after the request had left.
        assert_eq!(round(&db, &mut script).await.unwrap(), "synced@1");
        assert_eq!(*calls.lock().unwrap(), ["write a", "read a"]);
    });
}

fn page(coverage: Coverage, changes: Changes) -> Result<Batch, Failure> {
    Ok(Batch { coverage, changes })
}

#[test]
fn unusable_pages_commit_nothing_and_never_loop() {
    let delta = |cursor: &str, more| Coverage::Delta {
        cursor: cursor.into(),
        more,
    };
    let compare = |after: &str| Coverage::Compare {
        cursor: "s1".into(),
        after: after.into(),
    };
    let put = |n: usize, body: &str| {
        let item = Item::Put(body.into(), Envelope::default(), Marks::default());
        (n.to_string(), item)
    };
    let mark = || vec![("9".to_owned(), Item::Mark(Marks::default()))];
    let huge = "x".repeat(PAGE_BYTES);
    let subject = Envelope {
        subject: "x".repeat(LABEL + 1),
        ..Envelope::default()
    };
    let loud = Item::Put("x".into(), subject, Marks::default());
    let loud = ("1".to_owned(), loud);
    let protocol = Err(Stop::Server(Failure::Protocol));
    let expired = Err(Stop::Server(Failure::Expired));
    let cases = [
        // Over the cap, in changes or bytes.
        (
            vec![page(
                delta("s2", false),
                (0..=PAGE).map(|n| put(n, "x")).collect(),
            )],
            protocol,
            1,
        ),
        (
            vec![page(delta("s2", false), vec![put(1, &huge)])],
            Err(Stop::Server(Failure::Protocol)),
            1,
        ),
        (
            vec![page(delta("s2", false), vec![loud])],
            Err(Stop::Server(Failure::Protocol)),
            1,
        ),
        // More of nothing.
        (
            vec![page(delta("s1", true), vec![])],
            Err(Stop::Server(Failure::Protocol)),
            1,
        ),
        // A scan where a delta belongs.
        (
            vec![page(Coverage::Full("s2".into()), vec![])],
            Err(Stop::Server(Failure::Protocol)),
            1,
        ),
        // Marks for an unknown message: scan again once, 1 + reset + scan.
        (
            vec![page(delta("s2", false), mark())],
            Ok("synced@3".to_owned()),
            3,
        ),
        // A comparison that stands still. What it returned before that is kept.
        (
            vec![
                page(compare(""), vec![]),
                page(compare("5"), vec![put(1, "x")]),
                page(compare("5"), vec![put(2, "x")]),
                page(delta("s2", false), vec![]),
            ],
            Err(Stop::Server(Failure::Protocol)),
            3,
        ),
        (
            vec![
                page(compare(""), vec![]),
                page(compare("5"), vec![]),
                page(delta("s2", false), vec![]),
            ],
            Ok("synced@2".to_owned()),
            2,
        ),
        // Every position expires. Only the first is answered with a new scan.
        (
            vec![
                Err(Failure::Expired),
                page(Coverage::Part("p1".into()), vec![put(1, "x")]),
                Err(Failure::Expired),
            ],
            expired,
            3,
        ),
    ];
    let bench = Bench::new();
    for (account, (pages, expected, revision)) in (1..).zip(cases) {
        let mut script = Script {
            pages: pages.into(),
            ..Script::default()
        };
        let db = bench.db(account);
        run(async {
            let scope = queue(&db, &[]).await;
            assert_eq!(round(&db, &mut script).await, expected, "{account}");
            let at = db.ask(move |store| Ok(store.checkpoint(scope)?.revision()));
            assert_eq!(at.await.unwrap(), revision, "{account}");
            // The next round recovers.
            round(&db, &mut script).await.unwrap();
        });
    }
}

#[test]
fn a_write_that_cannot_be_sent_does_not_stop_reading() {
    let bench = Bench::new();
    let db = bench.db(1);
    let mut script = Script {
        writes: [Some(Written::NotSent(Failure::Protocol))].into(),
        pages: [page(
            Coverage::Delta {
                cursor: "s2".into(),
                more: false,
            },
            vec![],
        )]
        .into(),
        ..Script::default()
    };
    run(async {
        let scope = queue(&db, &["+$seen a"]).await;
        let result = round(&db, &mut script).await;
        assert_eq!(result, Err(Stop::Server(Failure::Protocol)));
        assert_eq!(*script.calls.lock().unwrap(), ["write a", "page"]);
        let left = db.ask(move |store| {
            let state = store.outstanding(scope)?.map(|(_, state)| state);
            Ok((store.checkpoint(scope)?.revision(), state))
        });
        let (revision, state) = left.await.unwrap();
        assert_eq!(revision, 2);
        assert!(matches!(state, Some(OperationState::Pending)));
    });
}

#[test]
fn a_pause_holds_the_account_across_sessions_and_ends() {
    let bench = Bench::new();
    let db = bench.db(1);
    let saved = || db.ask(|store| store.pause(1, since_1970()));
    let set = |pause, now| db.ask(move |store| store.set_pause(1, pause, now));
    let poll = |script| sync::<_, Smtp>(1, script, bench.events(), Arc::default(), None);
    let script = |answer| Script {
        pages: [Err(answer)].into(),
        ..Script::default()
    };
    let limit = |time| Duration::from_millis(time);
    run(async {
        for (asked, longest) in [
            (Some(limit(60_000)), limit(60_000)),
            (None, UNREADABLE_PAUSE),
            (Some(Duration::MAX), LONGEST_PAUSE),
        ] {
            set(None, since_1970()).await.unwrap();
            let paused = script(Failure::Paused(asked));
            let calls = paused.calls.clone();
            let mut session = std::pin::pin!(poll(paused));
            let mut left = None;
            for _ in 0..200 {
                assert!(timeout(limit(100), &mut session).await.is_err());
                left = saved().await.unwrap();
                if left.is_some() {
                    break;
                }
            }
            let left = left.expect("a saved pause");
            assert!(
                left <= longest && left > longest - limit(30_000),
                "{left:?}"
            );
            assert!(timeout(limit(200), &mut session).await.is_err());
            assert_eq!(calls.lock().unwrap().len(), 1);
            assert_eq!(bench.states().last().unwrap(), "paused");

            // The next session is as quiet.
            let next = script(Failure::Interrupted);
            let calls = next.calls.clone();
            assert!(timeout(limit(200), poll(next)).await.is_err());
            assert!(calls.lock().unwrap().is_empty());
        }

        // It waits only for what is left, half a second of a minute, so locking does not make a
        // pause longer. A refused login ends the task: the credentials are not tried again.
        let start = std::time::Instant::now();
        let begun = since_1970() - limit(59_500);
        set(Some(limit(60_000)), begun).await.unwrap();
        let refused = script(Failure::LoginRefused);
        timeout(limit(20_000), poll(refused)).await.unwrap();
        assert!(start.elapsed() > limit(450));
        assert_eq!(saved().await, Ok(None));
        assert_eq!(bench.states().last().unwrap(), "login-refused");
    });
}

#[test]
fn an_untrusted_certificate_is_shown_and_tried_again() {
    let bench = Bench::new();
    let script = Script {
        pages: [Err(Failure::Untrusted)].into(),
        ..Script::default()
    };
    run(async {
        let poll = sync::<_, Smtp>(1, script, bench.events(), Arc::default(), None);
        let mut poll = std::pin::pin!(poll);
        for _ in 0..100 {
            assert!(
                timeout(Duration::from_millis(100), &mut poll)
                    .await
                    .is_err()
            );
            if bench.states().len() > 3 {
                break;
            }
        }
    });
    let expected = ["fetching", "untrusted-certificate", "fetching", "synced@1"];
    assert_eq!(bench.states(), expected);
}

#[test]
fn a_lost_folder_does_not_stop_the_others() {
    struct Lost(Script);
    impl Mailbox for Lost {
        async fn folders(&mut self) -> Result<Vec<String>, Failure> {
            Ok(vec!["Lost".into(), "INBOX".into()])
        }
        async fn page(
            &mut self,
            folder: &str,
            from: Position<'_>,
            n: usize,
        ) -> Result<Batch, Failure> {
            match folder {
                "Lost" => Err(Failure::AccessLost),
                _ => self.0.page(folder, from, n).await,
            }
        }
        async fn write(&mut self, folder: &str, change: &Mutation) -> Written {
            self.0.write(folder, change).await
        }
        async fn observe(&mut self, folder: &str, id: &str) -> Result<Option<Marks>, Failure> {
            self.0.observe(folder, id).await
        }
        fn disconnect(&mut self) {}
    }
    let bench = Bench::new();
    let state = run(round(&bench.db(1), &mut Lost(Script::default())));
    assert_eq!(state.unwrap(), "synced@1,no-access-1");
}

#[test]
fn a_folder_that_breaks_the_protocol_does_not_stop_the_others() {
    struct Broken(Script);
    impl Mailbox for Broken {
        async fn folders(&mut self) -> Result<Vec<String>, Failure> {
            Ok(vec!["Broken".into(), "INBOX".into()])
        }
        async fn page(
            &mut self,
            folder: &str,
            from: Position<'_>,
            n: usize,
        ) -> Result<Batch, Failure> {
            match folder {
                "Broken" => Err(Failure::Protocol),
                _ => self.0.page(folder, from, n).await,
            }
        }
        async fn write(&mut self, folder: &str, change: &Mutation) -> Written {
            self.0.write(folder, change).await
        }
        async fn observe(&mut self, folder: &str, id: &str) -> Result<Option<Marks>, Failure> {
            self.0.observe(folder, id).await
        }
        fn disconnect(&mut self) {}
    }
    let bench = Bench::new();
    let db = bench.db(1);
    run(async {
        let result = round(&db, &mut Broken(Script::default())).await;
        assert_eq!(result, Err(Stop::Server(Failure::Protocol)));
        let revision = db.ask(|store| {
            let scope = store.bind(1, "INBOX")?;
            Ok(store.checkpoint(scope)?.revision())
        });
        assert_eq!(revision.await.unwrap(), 1);
    });
}

#[test]
fn retries_grow_with_jitter_and_saturate() {
    for (attempt, max) in [(1, 1000), (2, 2000), (3, 4000), (u32::MAX, 60000)] {
        assert_eq!(backoff(attempt, 0).as_millis(), max / 2);
        assert_eq!(backoff(attempt, max as u64 / 2).as_millis(), max);
    }
}

mod imap;
mod imap_idle;
mod listening;
mod stored;
mod turns;
mod wire;
