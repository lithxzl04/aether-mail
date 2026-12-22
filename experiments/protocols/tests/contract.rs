//! D27. One page contract, two protocol shapes, the real encrypted store. The servers are
//! in-memory models. Wire behaviour is covered by D9–26.
use aether_core::Scope;
use aether_storage::{Change, Marks, Page, Store};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

const PASS: &str = "synthetic contract trial";
const LIMIT: usize = 3;
const MAX_BYTES: usize = 1 << 20;

/// Where the committed state of a scope says to continue.
enum Position<'a> {
    Start,
    Resume(&'a str),
    Since(&'a str),
}

/// What a page covers. Both strings are opaque to everything but the adapter.
enum Coverage {
    /// Part of a full scan, continuing at the token.
    Part(String),
    /// The end of a full scan. The cursor dates from the start of the scan, so the next
    /// delta reports whatever changed meanwhile.
    Full(String),
    /// Replaying from `cursor` must report everything not yet returned. Without `more` the
    /// scope is current as of when the server made the report, not as of now.
    Delta { cursor: String, more: bool },
}

/// Text and marks by ID. `None` deletes. No text means only the marks changed.
type Changes = Vec<(String, Option<(Option<String>, Marks)>)>;

struct Batch {
    coverage: Coverage,
    changes: Changes,
}

#[derive(Debug, PartialEq)]
enum Failure {
    /// The position means nothing to the server any more. Only a new scan helps.
    Expired,
    /// The server broke the protocol, or the adapter broke this contract.
    Protocol,
}

trait Mailbox {
    /// Read only. After any error, dropped call or failed commit the caller reconnects.
    fn page(&mut self, from: Position<'_>, limit: usize) -> Result<Batch, Failure>;
}

fn read(
    store: &Store,
    scope: Scope,
    mailbox: &mut dyn Mailbox,
) -> (aether_core::Checkpoint, bool, Result<Batch, Failure>) {
    let base = store.checkpoint(scope).unwrap();
    let resume = store.continuation(scope).unwrap();
    let from = match (base.cursor(), &resume) {
        (Some(cursor), _) => Position::Since(cursor),
        (None, Some(token)) => Position::Resume(token),
        (None, None) => Position::Start,
    };
    let started = !matches!(from, Position::Start);
    let batch = mailbox.page(from, LIMIT);
    (base, started, batch)
}

#[derive(Debug, PartialEq)]
enum Next {
    Current,
    More,
    /// The scan starts again. The old connection may hold a report for the old position.
    Reconnect,
}

/// Fetch and commit one page.
fn step(store: &mut Store, scope: Scope, mailbox: &mut dyn Mailbox) -> Result<Next, Failure> {
    let (base, started, batch) = read(store, scope, mailbox);
    let batch = match batch {
        // A scan that cannot even start must not loop.
        Err(Failure::Expired) if started => {
            store.apply(&base, Page::Reset, &[]).unwrap();
            return Ok(Next::Reconnect);
        }
        batch => batch?,
    };
    let bytes: usize = batch
        .changes
        .iter()
        .map(|(id, new)| {
            let body = new.as_ref().and_then(|(body, _)| body.as_ref());
            id.len() + body.map_or(0, String::len)
        })
        .sum();
    if batch.changes.len() > LIMIT || bytes > MAX_BYTES {
        return Err(Failure::Protocol);
    }
    let (page, more) = match batch.coverage {
        Coverage::Part(token) => (Page::More(token), true),
        Coverage::Full(cursor) => (Page::Complete(cursor), true),
        Coverage::Delta { cursor, more } => (Page::Delta(cursor), more),
    };
    let changes: Vec<_> = batch
        .changes
        .iter()
        .map(|(id, new)| match new {
            Some((Some(body), marks)) => Change::Put { id, body, marks },
            Some((None, marks)) => Change::Mark { id, marks },
            None => Change::Delete { id },
        })
        .collect();
    store.apply(&base, page, &changes).unwrap();
    Ok(if more { Next::More } else { Next::Current })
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
    busy: bool,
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
    fn message(&self, id: u32, text: bool) -> Option<(Option<String>, Marks)> {
        let Mail { key, seen } = self.mail.get(&id)?;
        let mut marks = Marks::default();
        if *seen {
            marks.flags.insert("$seen".into());
        }
        Some((text.then(|| format!("all k{key}")), marks))
    }
}

type Shared = Rc<RefCell<Server>>;

/// Email/query and Email/get for scans, Email/changes and Email/get for deltas.
struct Jmap(Shared);

impl Jmap {
    // JMAP IDs never change, so the epoch stands for the account's identity.
    fn hydrate(&self, ids: Vec<(u32, bool)>) -> Changes {
        self.0.borrow_mut().race();
        let server = self.0.borrow();
        // notFound is a deletion. Its own entry may be on a later page or never come.
        ids.into_iter()
            .map(|(id, text)| (format!("{}-{id}", server.epoch), server.message(id, text)))
            .collect()
    }

    fn scan(&self, state: u64, anchor: Option<u32>) -> Result<Batch, Failure> {
        let ids: Vec<u32> = {
            let server = self.0.borrow();
            if state < server.oldest || anchor.is_some_and(|id| !server.mail.contains_key(&id)) {
                return Err(Failure::Expired);
            }
            let after = anchor.map_or(0, |id| id + 1);
            server
                .mail
                .range(after..)
                .map(|(&id, _)| id)
                .take(LIMIT)
                .collect()
        };
        let coverage = match ids.last() {
            Some(last) if ids.len() == LIMIT => Coverage::Part(format!("{state} {last}")),
            _ => Coverage::Full(state.to_string()),
        };
        let changes = self.hydrate(ids.into_iter().map(|id| (id, true)).collect());
        Ok(Batch { coverage, changes })
    }
}

impl Mailbox for Jmap {
    fn page(&mut self, from: Position<'_>, limit: usize) -> Result<Batch, Failure> {
        match from {
            Position::Start => {
                let state = self.0.borrow().state;
                self.0.borrow_mut().race();
                self.scan(state, None)
            }
            Position::Resume(token) => {
                let (state, anchor) = token.split_once(' ').unwrap();
                self.scan(state.parse().unwrap(), Some(anchor.parse().unwrap()))
            }
            Position::Since(cursor) => {
                let since: u64 = cursor.parse().unwrap();
                let (mut ids, mut state) = (Vec::new(), since);
                let more = {
                    let server = self.0.borrow();
                    if since < server.oldest {
                        return Err(Failure::Expired);
                    }
                    for &(at, id, _) in server.log.iter().filter(|(at, ..)| *at > since) {
                        if !ids.iter().any(|&(known, _)| known == id) {
                            if ids.len() == limit {
                                break;
                            }
                            ids.push((id, server.created_since(since, id)));
                        }
                        state = at;
                    }
                    state < server.state
                };
                let cursor = state.to_string();
                let changes = self.hydrate(ids);
                Ok(Batch {
                    coverage: Coverage::Delta { cursor, more },
                    changes,
                })
            }
        }
    }
}

/// UID windows for scans, SELECT with QRESYNC for deltas. QRESYNC reports have no
/// intermediate modseq, so a long one keeps the old cursor until its last page.
struct Imap {
    server: Shared,
    rest: Option<(Changes, String)>,
}

impl Imap {
    fn scan(&self, epoch: u32, modseq: u64, first: u32, end: u32) -> Result<Batch, Failure> {
        self.server.borrow_mut().race();
        let server = self.server.borrow();
        if epoch != server.epoch {
            return Err(Failure::Expired);
        }
        let stop = end.min(first + LIMIT as u32);
        let changes = (first..stop)
            .filter_map(|uid| Some((format!("{epoch}/{uid}"), Some(server.message(uid, true)?))))
            .collect();
        let coverage = if stop < end {
            Coverage::Part(format!("{epoch} {modseq} {stop} {end}"))
        } else {
            Coverage::Full(format!("{epoch} {modseq}"))
        };
        Ok(Batch { coverage, changes })
    }
}

fn numbers(token: &str) -> Vec<u64> {
    token.split(' ').map(|n| n.parse().unwrap()).collect()
}

impl Mailbox for Imap {
    fn page(&mut self, from: Position<'_>, limit: usize) -> Result<Batch, Failure> {
        match from {
            Position::Start => {
                let (epoch, modseq, end) = {
                    let server = self.server.borrow();
                    (server.epoch, server.state, server.next)
                };
                self.scan(epoch, modseq, 1, end)
            }
            Position::Resume(token) => {
                let n = numbers(token);
                self.scan(n[0] as u32, n[1], n[2] as u32, n[3] as u32)
            }
            Position::Since(cursor) => {
                let n = numbers(cursor);
                let server = self.server.borrow();
                if n[0] != u64::from(server.epoch) {
                    return Err(Failure::Expired);
                }
                let (mut rest, done) = self.rest.take().unwrap_or_else(|| {
                    let mut uids: Vec<u32> = server
                        .log
                        .iter()
                        .filter(|(at, ..)| *at > n[1])
                        .map(|&(_, uid, _)| uid)
                        .collect();
                    uids.sort_unstable();
                    uids.dedup();
                    let report = uids
                        .into_iter()
                        .map(|uid| {
                            let text = server.created_since(n[1], uid);
                            (format!("{}/{uid}", n[0]), server.message(uid, text))
                        })
                        .collect();
                    (report, format!("{} {}", n[0], server.state))
                });
                let changes = rest.drain(..limit.min(rest.len())).collect();
                let more = !rest.is_empty();
                let cursor = if more {
                    self.rest = Some((rest, done));
                    cursor.to_owned()
                } else {
                    done
                };
                Ok(Batch {
                    coverage: Coverage::Delta { cursor, more },
                    changes,
                })
            }
        }
    }
}

fn connect(jmap: bool, server: &Shared) -> Box<dyn Mailbox> {
    let server = server.clone();
    if jmap {
        Box::new(Jmap(server))
    } else {
        Box::new(Imap { server, rest: None })
    }
}

fn found(store: &Store, scope: Scope, word: &str) -> Vec<String> {
    let mut ids = store.search(scope, word).unwrap();
    ids.sort_unstable();
    ids
}

#[test]
fn both_protocol_shapes_converge_on_the_server_after_random_faults() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("profile");
    Store::create(&dir, PASS).unwrap();
    let mut store = Store::unlock(&dir, PASS).unwrap();
    let (mut resets, mut lost, mut split) = (0, 0, 0);
    for seed in 1..=40_u64 {
        for jmap in [true, false] {
            let account = if jmap { 1 } else { 2 };
            let scope = Scope { account, id: seed };
            let server = Rc::new(RefCell::new(Server::new(
                seed.wrapping_mul(0x9e37_79b9_7f4a_7c15),
            )));
            let mut dice = Random(seed ^ 0x5555);
            let mut mailbox = connect(jmap, &server);
            for _ in 0..60 {
                match dice.below(20) {
                    0 => server.borrow_mut().forget(),
                    1..=9 => server.borrow_mut().edit(),
                    10 => mailbox = connect(jmap, &server),
                    11 | 12 => {
                        // The page arrived, but a lock or crash came before its commit.
                        let _ = read(&store, scope, &mut *mailbox);
                        mailbox = connect(jmap, &server);
                        lost += 1;
                    }
                    _ => {
                        let before = store.checkpoint(scope).unwrap();
                        let next = step(&mut store, scope, &mut *mailbox).unwrap();
                        let after = store.checkpoint(scope).unwrap();
                        if let (false, Some(old), Some(new)) =
                            (jmap, before.cursor(), after.cursor())
                        {
                            // Only a new scan may move a scope to another epoch.
                            assert_eq!(numbers(old)[0], numbers(new)[0], "seed {seed}");
                        }
                        if next == Next::Reconnect {
                            mailbox = connect(jmap, &server);
                            resets += 1;
                        }
                        split += u32::from(before.cursor().is_some() && next == Next::More);
                    }
                }
            }
            server.borrow_mut().busy = false;
            // A split report is as old as its first page, so poll once more after it.
            let (mut steps, mut polls) = (0, 0);
            while polls < 2 {
                match step(&mut store, scope, &mut *mailbox).unwrap() {
                    Next::Current => polls += 1,
                    Next::More => {}
                    Next::Reconnect => mailbox = connect(jmap, &server),
                }
                steps += 1;
                assert!(steps < 100, "no progress: seed {seed} jmap {jmap}");
            }

            let server = server.borrow();
            let name = |id: u32| {
                let join = if jmap { '-' } else { '/' };
                format!("{}{join}{id}", server.epoch)
            };
            let mut expected: Vec<_> = server.mail.keys().map(|&id| name(id)).collect();
            expected.sort_unstable();
            let case = format!("seed {seed} jmap {jmap}");
            assert_eq!(found(&store, scope, "all"), expected, "{case}");
            for (&id, mail) in &server.mail {
                let word = format!("k{}", mail.key);
                assert_eq!(found(&store, scope, &word), [name(id)], "{case}");
                let marks = store.marks(scope, &name(id)).unwrap().unwrap();
                assert_eq!(marks.flags.contains("$seen"), mail.seen, "{case}");
            }
        }
    }
    // The faults this trial exists for did happen.
    println!("resets {resets} lost {lost} split {split}");
    assert!(resets > 20 && lost > 100 && split > 100);
}

struct Oversized;

impl Mailbox for Oversized {
    fn page(&mut self, _: Position<'_>, limit: usize) -> Result<Batch, Failure> {
        let put = |n: usize| {
            (
                n.to_string(),
                Some((Some("all".to_owned()), Marks::default())),
            )
        };
        let coverage = Coverage::Full("s1".into());
        Ok(Batch {
            coverage,
            changes: (0..=limit).map(put).collect(),
        })
    }
}

struct NeverStarts;

impl Mailbox for NeverStarts {
    fn page(&mut self, _: Position<'_>, _: usize) -> Result<Batch, Failure> {
        Err(Failure::Expired)
    }
}

#[test]
fn a_page_over_the_cap_or_a_scan_that_cannot_start_commits_nothing() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("profile");
    Store::create(&dir, PASS).unwrap();
    let mut store = Store::unlock(&dir, PASS).unwrap();
    let scope = Scope { account: 1, id: 1 };
    let bad: [(&mut dyn Mailbox, _); 2] = [
        (&mut Oversized, Failure::Protocol),
        (&mut NeverStarts, Failure::Expired),
    ];
    for (mailbox, failure) in bad {
        assert_eq!(step(&mut store, scope, mailbox), Err(failure));
        assert_eq!(store.checkpoint(scope).unwrap().revision(), 0);
    }
}

// A write refused before it left the process (D25) is ready again. Until schema v5 the store
// could not do this.
#[test]
fn an_intent_that_never_left_returns_to_the_queue() {
    use aether_storage::Operation;
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("profile");
    Store::create(&dir, PASS).unwrap();
    let mut store = Store::unlock(&dir, PASS).unwrap();
    let scope = Scope { account: 1, id: 1 };
    let base = store.checkpoint(scope).unwrap();
    let base = store
        .apply(&base, Page::Complete("s1".into()), &[])
        .unwrap();
    let flag = Operation {
        id: [1; 16],
        payload: b"mark read".to_vec(),
    };
    store.enqueue(&base, &flag).unwrap();
    assert!(store.claim(scope).unwrap().is_some());
    // Queueing it again is deduplicated and changes nothing.
    store.enqueue(&base, &flag).unwrap();
    assert!(store.claim(scope).unwrap().is_none());
    store.release(scope, flag.id).unwrap();
    assert_eq!(store.claim(scope).unwrap().unwrap().id, flag.id);
}
