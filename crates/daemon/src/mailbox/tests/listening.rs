//! The driver with a server that says when something is new (ADR-0027).
use super::*;
use tokio::sync::Notify;

/// What a call of `listen` ends with, if `stop` does not end it.
#[derive(Clone, Copy)]
enum Heard {
    /// At the next `post`.
    Post,
    News,
    Fails(Failure),
}

/// Two folders. The inbox gets as many messages as `mail` says.
struct Ears {
    heard: Heard,
    post: Arc<Notify>,
    mail: Arc<AtomicUsize>,
    calls: Arc<Mutex<Vec<String>>>,
}

impl Ears {
    fn new(heard: Heard) -> Self {
        Self {
            heard,
            post: Arc::default(),
            mail: Arc::default(),
            calls: Arc::default(),
        }
    }

    fn note(&self, call: impl Into<String>) {
        self.calls.lock().unwrap().push(call.into());
    }
}

impl Mailbox for Ears {
    async fn folders(&mut self) -> Result<Vec<String>, Failure> {
        Ok(vec!["INBOX".into(), "Lists".into()])
    }

    async fn page(&mut self, folder: &str, from: Position<'_>, _: usize) -> Result<Batch, Failure> {
        self.note(format!("page {folder}"));
        let Position::Since(cursor) = from else {
            return page(Coverage::Full("0".into()), Vec::new());
        };
        let (known, now) = (cursor.parse().unwrap(), self.mail.load(Ordering::SeqCst));
        let new = (known..now).filter(|_| folder == "INBOX");
        let new = new.map(|n| put(&format!("m{n}"))).collect();
        let cursor = now.to_string();
        page(
            Coverage::Delta {
                cursor,
                more: false,
            },
            new,
        )
    }

    async fn write(&mut self, _: &str, _: &Mutation) -> Written {
        unreachable!()
    }

    async fn observe(&mut self, _: &str, _: &str) -> Result<Option<Marks>, Failure> {
        unreachable!()
    }

    async fn bodies(&mut self, _: &str, ids: &[String], limit: u32) -> Bodies {
        let open = if limit == TEXT_BYTES { "text" } else { "open" };
        self.note(format!("{open} {}", ids.join(" ")));
        Ok(ids.iter().map(body).collect())
    }

    async fn listen(
        &mut self,
        stop: Pin<&mut (impl Future<Output = ()> + Send)>,
    ) -> Result<Option<String>, Failure> {
        self.note("listen");
        match self.heard {
            Heard::News => Ok(Some("INBOX".into())),
            Heard::Fails(failure) => Err(failure),
            Heard::Post => {
                let heard = unless(stop, self.post.notified()).await;
                if heard.is_none() {
                    self.note("stopped");
                }
                Ok(heard.map(|()| "INBOX".into()))
            }
        }
    }

    fn disconnect(&mut self) {
        self.note("disconnect");
    }
}

/// Waits until this many calls were made, and takes them.
async fn made(calls: &Mutex<Vec<String>>, count: usize) -> Vec<String> {
    let enough = async {
        while calls.lock().unwrap().len() < count {
            sleep(Duration::from_millis(5)).await;
        }
    };
    let enough = timeout(POLL / 2, enough).await;
    let calls = std::mem::take(&mut *calls.lock().unwrap());
    assert!(enough.is_ok(), "{calls:?}");
    calls
}

#[test]
fn a_hint_brings_new_mail_and_its_text_without_a_look_at_everything() {
    let bench = Bench::new();
    let (db, events) = (bench.db(1), bench.events());
    let ears = Ears::new(Heard::Post);
    let (post, mail, calls) = (ears.post.clone(), ears.mail.clone(), ears.calls.clone());
    let wishes = Arc::<Wishes>::default();
    run(async {
        let task = sync(1, ears, events, wishes.clone(), None::<(Smtp, Outbox)>);
        let task = tokio::spawn(task);
        // A scan is followed by a look at what changed meanwhile.
        let first = ["page INBOX", "page INBOX", "page Lists", "page Lists"];
        assert_eq!(made(&calls, 5).await, [&first[..], &["listen"]].concat());

        mail.store(1, Ordering::SeqCst);
        let start = Instant::now();
        post.notify_one();
        assert_eq!(made(&calls, 3).await, ["page INBOX", "text m0", "listen"]);
        let took = start.elapsed();
        assert!((SETTLE..SETTLE * 2).contains(&took), "{took:?}");

        // The user goes first, and the server is heard again afterwards.
        let scope = db.ask(|store| store.bind(1, "INBOX")).await.unwrap();
        wishes.open(scope, "m0".into());
        assert_eq!(made(&calls, 2).await, ["stopped", "listen"]);
        mail.store(2, Ordering::SeqCst);
        wishes.change();
        assert_eq!(made(&calls, 2).await, ["stopped", "listen"]);
        // Both at once cost one look.
        post.notify_one();
        wishes.change();
        let calls = made(&calls, 3).await;
        let looks = calls.iter().filter(|call| *call == "page INBOX").count();
        assert!(looks <= 1, "{calls:?}");
        task.abort();
    });
}

#[test]
fn a_server_that_reports_without_end_or_fails_costs_little() {
    let bench = Bench::new();
    let cases = [
        Heard::News,
        Heard::Fails(Failure::Interrupted),
        Heard::Fails(Failure::LoginRefused),
        Heard::Fails(Failure::Paused(Some(Duration::from_secs(60)))),
    ];
    let mut tasks = Vec::new();
    let mut all = Vec::new();
    run(async {
        for (account, heard) in (1..).zip(cases) {
            let ears = Ears::new(heard);
            all.push(ears.calls.clone());
            let wishes = Arc::<Wishes>::default();
            let task = sync(
                account,
                ears,
                bench.events(),
                wishes,
                None::<(Smtp, Outbox)>,
            );
            tasks.push(tokio::spawn(task));
        }
        sleep(SETTLE * (HINTS + 2)).await;
        let count = |account: usize, call: &str| {
            let calls = all[account - 1].lock().unwrap();
            calls.iter().filter(|other| *other == call).count()
        };
        let hints = HINTS as usize;
        assert_eq!((count(1, "listen"), count(1, "disconnect")), (hints, 0));
        assert_eq!(
            (count(1, "page INBOX"), count(1, "page Lists")),
            (2 + hints, 2)
        );
        for account in 2..=4 {
            assert_eq!(count(account, "listen"), 1, "{account}");
            assert_eq!(count(account, "disconnect"), 1, "{account}");
            assert_eq!(count(account, "page INBOX"), 2, "{account}");
        }
        // Only the pause concerns the user, and it is kept for the next unlock.
        let states = bench.states();
        assert_eq!(states.iter().filter(|state| *state == "paused").count(), 1);
        let known = |state: &String| {
            ["fetching", "paused"].contains(&&**state) || state.starts_with("synced")
        };
        assert!(states.iter().all(known), "{states:?}");
        for account in 1..=4 {
            let db = bench.db(account);
            let pause = db.ask(move |store| store.pause(account, since_1970()));
            assert_eq!(pause.await.unwrap().is_some(), account == 4);
        }
        tasks.iter().for_each(|task| task.abort());
    });
}
