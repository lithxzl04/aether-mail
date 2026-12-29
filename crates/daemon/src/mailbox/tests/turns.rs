//! What goes first while a round goes on, and that a scan still ends (ADR-0030).
use super::*;

/// What happens while a page of the scan is on its way, by the number of the page.
type Meanwhile = Box<dyn FnMut(usize, &mut Store) + Send>;

/// Three folders. The one in the middle is scanned in pages of one message. Aether changes
/// messages in the last one.
struct Long {
    pages: usize,
    /// There is one more, before the long one.
    trash: bool,
    db: Db,
    wishes: Arc<Wishes>,
    meanwhile: Arc<Mutex<Meanwhile>>,
    /// The next answers to `write`, if not `Done`, and to a look at the inbox.
    writes: Vec<Written>,
    inbox: Vec<Failure>,
    calls: Arc<Mutex<Vec<String>>>,
}

impl Long {
    fn new(
        bench: &Bench,
        account: u64,
        pages: usize,
        meanwhile: impl FnMut(usize, &mut Store) + Send + 'static,
    ) -> Self {
        Self {
            pages,
            trash: false,
            db: bench.db(account),
            wishes: Arc::default(),
            meanwhile: Arc::new(Mutex::new(Box::new(meanwhile))),
            writes: Vec::new(),
            inbox: Vec::new(),
            calls: Arc::default(),
        }
    }

    fn note(&self, call: String) {
        self.calls.lock().unwrap().push(call);
    }

    fn urgent(&self) -> Urgent<Taker> {
        Urgent::new(self.wishes.clone(), None)
    }

    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }
}

impl Mailbox for Long {
    async fn folders(&mut self) -> Result<Vec<String>, Failure> {
        let mut folders = vec!["INBOX", "Long", "Other"];
        if self.trash {
            folders.insert(1, "Trash");
        }
        Ok(folders.into_iter().map(str::to_owned).collect())
    }

    async fn mailboxes(&mut self, folder: &str) -> Result<Vec<Place>, Failure> {
        let role = match folder {
            "INBOX" => Some("inbox"),
            "Trash" => Some("trash"),
            _ => None,
        };
        Ok(vec![Place {
            remote: String::new(),
            name: folder.into(),
            role: role.map(str::to_owned),
        }])
    }

    async fn page(&mut self, folder: &str, from: Position<'_>, _: usize) -> Result<Batch, Failure> {
        let at = match from {
            Position::Start => 0,
            Position::Resume(token) => token.parse().unwrap(),
            Position::Since(cursor) => {
                self.note(format!("look {folder}"));
                if let Some(failure) = self.inbox.pop().filter(|_| folder == "INBOX") {
                    return Err(failure);
                }
                let (cursor, more) = (cursor.to_owned(), false);
                return page(Coverage::Delta { cursor, more }, Vec::new());
            }
            Position::Compare { .. } => unreachable!(),
        };
        if folder != "Long" {
            self.note(format!("scan {folder}"));
            return page(Coverage::Full("s".into()), vec![put("a"), put("b")]);
        }
        self.note(format!("page {at}"));
        let meanwhile = self.meanwhile.clone();
        let happens = move |store: &mut Store| {
            meanwhile.lock().unwrap()(at, store);
            Ok(())
        };
        self.db.ask(happens).await.unwrap();
        let coverage = match at + 1 < self.pages {
            true => Coverage::Part((at + 1).to_string()),
            false => Coverage::Full("s".into()),
        };
        page(coverage, vec![put(&format!("l{at}"))])
    }

    async fn write(&mut self, folder: &str, change: &Mutation) -> Written {
        self.note(format!("write {folder} {}", change.id));
        self.writes.pop().unwrap_or(Written::Done)
    }

    async fn relocate(&mut self, folder: &str, wish: &Move) -> Written {
        self.note(format!("move {folder} {}", wish.id));
        Written::Done
    }

    async fn observe(&mut self, _: &str, _: &str) -> Result<Option<Marks>, Failure> {
        unreachable!()
    }

    async fn bodies(&mut self, _: &str, ids: &[String], _: u32) -> Bodies {
        self.note(format!("open {}", ids.join(" ")));
        Ok(ids.iter().map(body).collect())
    }

    async fn piece(
        &mut self,
        _: &str,
        id: &str,
        _: &str,
        from: u64,
    ) -> Result<Option<Piece>, Failure> {
        self.note(format!("piece {id} {from}"));
        Ok(None)
    }

    fn disconnect(&mut self) {
        self.note("disconnect".into());
    }
}

/// Takes every message.
struct Taker(Arc<Mutex<Vec<String>>>);

impl Transport for Taker {
    type Data = ();
    async fn open(&mut self, attempt: &aether_storage::Attempt) -> outbox::Opened<()> {
        let ok = |to: &String| (to.clone(), OK);
        outbox::Opened::Ready((), attempt.recipients.iter().map(ok).collect())
    }
    async fn content(&mut self, (): (), _: &[u8]) -> Option<aether_storage::Reply> {
        self.0.lock().unwrap().push("send".into());
        Some(OK)
    }
}

const OK: aether_storage::Reply = aether_storage::Reply {
    code: 250,
    enhanced: None,
};

/// Asks for a flag of a message in the last folder.
fn star(store: &mut Store, account: u64, id: &str, on: bool) {
    let scope = store.bind(account, "Other").unwrap();
    let (id, flag) = (id.to_owned(), "$flagged".to_owned());
    assert!(store.set_flag(scope, &Mutation { id, flag, on }).unwrap());
}

/// Fills the first and the last folder.
async fn fill(db: &Db) -> [Scope; 3] {
    let account = db.account;
    let fill = move |store: &mut Store| {
        let mut scope = |folder, full| {
            let scope = store.bind(account, folder)?;
            if full {
                let base = store.checkpoint(scope)?;
                let put = ["a", "b", "c"].map(|id| Change::Put {
                    id,
                    body: "",
                    envelope: &NAMELESS,
                    marks: &NOTHING,
                });
                store.apply(&base, Page::Complete("s".into()), &put)?;
            }
            Ok::<_, Error>(scope)
        };
        Ok([
            scope("INBOX", true)?,
            scope("Long", false)?,
            scope("Other", true)?,
        ])
    };
    db.ask(fill).await.unwrap()
}

static NAMELESS: Envelope = Envelope {
    sender: String::new(),
    subject: String::new(),
    received: 0,
};

#[test]
fn what_the_user_waits_for_goes_between_two_pages_of_a_scan() {
    let bench = Bench::new();
    let db = bench.db(1);
    let (bell, _rung) = UnixStream::pair().unwrap();
    run(async {
        let [inbox, _, other] = fill(&db).await;
        let mut long = Long::new(&bench, 1, 6, |_, _| ());
        let wishes = long.wishes.clone();
        let happens = move |page, store: &mut Store| match page {
            0 => {
                star(store, 1, "a", true);
                wishes.change();
                let (answer, _) = oneshot::channel();
                wishes.want(Want {
                    scope: other,
                    id: "b".into(),
                    piece: Some(("p".into(), 0)),
                    answer,
                    taken: Arc::default(),
                    bell: Bell(bell.try_clone().unwrap()),
                });
                wishes.open(inbox, "a".into());
                wishes.open(inbox, "b".into());
            }
            // It can still be taken back, and is sent once that is over.
            2 => {
                let (id, to) = ("b".to_owned(), Goal::Trash);
                let until = since_1970() + Duration::from_millis(300);
                let asked = store.set_move(other, &Move { id, to }, until).unwrap();
                assert_eq!(asked, aether_storage::Asked::Stored);
                wishes.change();
            }
            3 => thread::sleep(Duration::from_millis(400)),
            _ => {}
        };
        *long.meanwhile.lock().unwrap() = Box::new(happens);
        // The folder that a move needs.
        long.trash = true;
        let mut urgent = long.urgent();
        let round = super::super::round(&db, &mut long, &mut urgent, true, None).await;
        assert_eq!(round.unwrap().folders.len(), 4);
        // The question about the file was dropped, so nobody waits for that.
        let expected = [
            "look INBOX",
            "scan Trash",
            "look Trash",
            "page 0",
            "open b",
            "open a",
            "write Other a",
            "page 1",
            "page 2",
            "page 3",
            "move Other b",
            "page 4",
            "page 5",
            "look Long",
            "look Other",
        ];
        assert_eq!(long.calls(), expected);
        // The folder where it went to should show it soon.
        assert!(urgent.soon && urgent.held.is_none());
    });
}

#[test]
fn a_file_goes_on_between_the_pages_and_nobody_can_stop_a_scan() {
    let bench = Bench::new();
    let db = bench.db(1);
    let (bell, _rung) = UnixStream::pair().unwrap();
    run(async {
        let [inbox, _, other] = fill(&db).await;
        let mut long = Long::new(&bench, 1, 20, |_, _| ());
        let wishes = long.wishes.clone();
        let mut waiting = Vec::new();
        // As much as possible at every page.
        let happens = move |page, store: &mut Store| {
            star(store, 1, "a", page % 2 == 0);
            wishes.change();
            wishes.open(inbox, "a".into());
            let (answer, answered) = oneshot::channel();
            waiting.push(answered);
            wishes.want(Want {
                scope: other,
                id: "b".into(),
                piece: Some(("p".into(), page as u64)),
                answer,
                taken: Arc::default(),
                bell: Bell(bell.try_clone().unwrap()),
            });
        };
        *long.meanwhile.lock().unwrap() = Box::new(happens);
        let mut urgent = long.urgent();
        let round = super::super::round(&db, &mut long, &mut urgent, true, None);
        round.await.unwrap();
        let calls = long.calls();
        let between = &calls[1..calls.iter().position(|call| call == "page 19").unwrap()];
        // As much as possible of the message was fetched the first time.
        let opened = between.iter().filter(|call| call.starts_with("open"));
        assert_eq!(opened.count(), 1, "{calls:?}");
        let others = between.iter().filter(|call| !call.starts_with("open"));
        let expected = (0..19).flat_map(|n| {
            [
                format!("page {n}"),
                format!("piece b {n}"),
                "write Other a".into(),
            ]
        });
        assert!(others.cloned().eq(expected), "{calls:?}");
    });
}

#[test]
fn the_inbox_is_looked_at_during_a_long_scan_and_never_scanned_there() {
    let bench = Bench::new();
    let old = || Instant::now() - POLL;
    run(async {
        for (account, failure, disconnected) in [
            (1, None, false),
            // Its position is void, or the server fails at it. The scan goes on.
            (2, Some(Failure::Expired), true),
            (3, Some(Failure::AccessLost), true),
        ] {
            let db = bench.db(account);
            let [inbox, scope, _] = fill(&db).await;
            let mut long = Long::new(&bench, account, 3, |_, _| ());
            long.inbox = failure.into_iter().collect();
            let mut urgent = long.urgent();
            urgent.inbox = Some(("INBOX".into(), inbox, old()));
            let pulled = super::super::pull(&db, &mut long, &mut urgent, "Long", scope).await;
            assert_eq!(pulled, Ok(true));
            let mut calls = long.calls();
            let ended = calls.iter().filter(|call| *call == "disconnect").count();
            assert_eq!(ended > 0, disconnected, "{calls:?}");
            calls.retain(|call| call != "disconnect");
            let expected = ["page 0", "look INBOX", "page 1", "page 2", "look Long"];
            assert_eq!(calls, expected, "{account}");
            assert_eq!(urgent.void, account == 2);
            let looked = urgent.inbox.as_ref().unwrap().2;
            assert!(looked.elapsed() < POLL / 2);
            // Its own scan is not interrupted for that.
            let mut long = Long::new(&bench, account, 3, |_, _| ());
            urgent.inbox = Some(("Long".into(), scope, old()));
            db.ask(move |store| {
                let base = store.checkpoint(scope)?;
                store.apply(&base, Page::Reset, &[])
            })
            .await
            .unwrap();
            let pulled = super::super::pull(&db, &mut long, &mut urgent, "Long", scope).await;
            assert_eq!(pulled, Ok(true));
            assert_eq!(long.calls(), ["page 0", "page 1", "page 2", "look Long"]);
        }

        // It gets its turn in the same round.
        let db = bench.db(4);
        let [inbox, ..] = fill(&db).await;
        let mut long = Long::new(&bench, 4, 2, move |page, store| {
            if page == 0 {
                let base = store.checkpoint(inbox).unwrap();
                store.apply(&base, Page::Reset, &[]).unwrap();
            }
        });
        let mut urgent = long.urgent();
        urgent.void = true;
        let round = super::super::round(&db, &mut long, &mut urgent, true, None);
        round.await.unwrap();
        let expected = [
            "look INBOX",
            "look INBOX",
            "page 0",
            "page 1",
            "look Long",
            "look Other",
        ];
        assert_eq!(long.calls(), expected);
        let state = super::super::round(&db, &mut long, &mut urgent, true, None).await;
        assert!(state.unwrap().state.is_some());
        assert_eq!(long.calls()[..2], ["scan INBOX", "look INBOX"]);
    });
}

#[test]
fn a_change_that_fails_in_between_does_not_lose_the_place_in_the_scan() {
    let bench = Bench::new();
    let cases = [
        (Failure::Protocol, true),
        (Failure::AccessLost, true),
        (Failure::Expired, true),
        (Failure::Interrupted, false),
    ];
    for (account, (failure, goes_on)) in (1..).zip(cases) {
        let db = bench.db(account);
        run(async {
            let [_, scope, other] = fill(&db).await;
            let mut long = Long::new(&bench, account, 4, |_, _| ());
            let wishes = long.wishes.clone();
            let happens = move |page, store: &mut Store| {
                if page == 1 {
                    star(store, account, "a", true);
                    wishes.change();
                }
            };
            *long.meanwhile.lock().unwrap() = Box::new(happens);
            long.writes = vec![Written::NotSent(failure)];
            let mut urgent = long.urgent();
            let pulled = super::super::pull(&db, &mut long, &mut urgent, "Long", scope).await;
            let mut calls = long.calls();
            if !goes_on {
                assert_eq!(pulled, Err(Stop::Server(failure)));
                let pulled = super::super::pull(&db, &mut long, &mut urgent, "Long", scope);
                assert_eq!(pulled.await, Ok(true));
                calls.extend(long.calls());
            }
            calls.retain(|call| call != "disconnect");
            let expected = [
                "page 0",
                "page 1",
                "write Other a",
                "page 2",
                "page 3",
                "look Long",
            ];
            assert_eq!(calls, expected, "{failure:?}");
            // It is still there, and a folder with a void position waits for its turn.
            let left = db.ask(move |store| Ok(store.outstanding(other)?.map(|(_, state)| state)));
            let blocked = left.await.unwrap() == Some(OperationState::Blocked);
            assert_eq!(blocked, failure == Failure::Expired);
        });
    }
}

#[test]
fn a_shared_login_sends_during_a_scan() {
    let bench = Bench::new();
    let db = bench.db(1);
    run(async {
        let [_, scope, _] = fill(&db).await;
        let mut long = Long::new(&bench, 1, 5, |_, _| ());
        let wishes = long.wishes.clone();
        let happens = move |page, store: &mut Store| {
            if page != 1 {
                return;
            }
            for id in [1, 2] {
                let draft = aether_storage::Draft {
                    account: 1,
                    ..Default::default()
                };
                let kept = store.save_draft(None, &draft, 0).unwrap();
                let out = aether_storage::Outgoing {
                    id: [id; 16],
                    sender: "me@example.test",
                    recipients: &["a@example.test"],
                    message: b"synthetic",
                };
                assert!(store.send_draft(kept, &out, false, 0).unwrap());
            }
            wishes.send();
        };
        *long.meanwhile.lock().unwrap() = Box::new(happens);
        let submission = Some((Taker(long.calls.clone()), bench.outbox()));
        let mut urgent = Urgent::new(long.wishes.clone(), submission);
        let pulled = super::super::pull(&db, &mut long, &mut urgent, "Long", scope).await;
        assert_eq!(pulled, Ok(true));
        // One at a time.
        let expected = [
            "page 0",
            "page 1",
            "send",
            "page 2",
            "send",
            "page 3",
            "page 4",
            "look Long",
        ];
        assert_eq!(long.calls(), expected);
        assert!(urgent.soon);
    });
}
