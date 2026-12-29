use aether_core::{CheckpointError, Scope};
use aether_storage::{
    Account, Calendar, Change, Envelope, Error, Marks, Operation, OperationState, Outgoing, Page,
    RecipientState, Refusal, Reply, Server, Servers, Store,
};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::PermissionsExt,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

const PASS: &str = "synthetic profile passphrase";
const A: Scope = Scope {
    account: u64::MAX,
    id: 7,
};
const B: Scope = Scope { account: 2, id: 7 };
static NONE: Marks = Marks {
    flags: BTreeSet::new(),
    mailboxes: BTreeSet::new(),
};
static BLANK: Envelope = Envelope {
    sender: String::new(),
    subject: String::new(),
    received: 0,
};
const PUT: Change = Change::Put {
    id: "7",
    body: "aetherprivatecanary",
    envelope: &BLANK,
    marks: &NONE,
};

fn op(n: u8) -> Operation {
    Operation {
        id: [n; 16],
        payload: b"synthetic delete intent".to_vec(),
    }
}

#[test]
fn offline_recovery_and_exclusive_lock() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("account");
    assert!(Store::create(&dir, "").is_err());
    assert!(!dir.exists());
    let code = Store::create(&dir, PASS).unwrap();
    assert!(Store::create(&dir, PASS).is_err());
    assert!(matches!(
        Store::unlock(&dir, "wrong"),
        Err(Error::Unreadable)
    ));
    let mut db = Store::unlock(&dir, PASS).unwrap();
    assert!(matches!(Store::unlock(&dir, PASS), Err(Error::Busy)));
    // Checking the passphrase needs no lock.
    assert!(matches!(
        Store::check(&dir, "wrong"),
        Err(Error::Unreadable)
    ));
    Store::check(&dir, PASS).unwrap();
    let base = db.checkpoint(A).unwrap();
    let next = db
        .apply(&base, Page::Complete("s1".into()), &[PUT])
        .unwrap();
    db.enqueue(&next, &op(1)).unwrap();
    for file in fs::read_dir(&dir).unwrap() {
        let data = fs::read(file.unwrap().path()).unwrap();
        for needle in [
            PASS,
            code.expose(),
            "aetherprivatecanary",
            "synthetic delete intent",
        ] {
            assert!(!data.windows(needle.len()).any(|s| s == needle.as_bytes()));
        }
    }
    drop(db);
    let before = fs::read(dir.join("key.db")).unwrap();
    assert!(matches!(
        Store::recover(&dir, &"0".repeat(64), "new"),
        Err(Error::Unreadable)
    ));
    assert_eq!(fs::read(dir.join("key.db")).unwrap(), before);
    fs::rename(dir.join("key.db"), root.path().join("lost")).unwrap();
    assert!(matches!(Store::unlock(&dir, PASS), Err(Error::NoKey)));
    assert!(!dir.join("key.db").exists());
    drop(Store::recover(&dir, code.expose(), "new").unwrap());
    assert!(Store::unlock(&dir, PASS).is_err());
    let db = Store::unlock(&dir, "new").unwrap();
    assert_eq!(db.search(A, "aetherprivatecanary").unwrap(), ["7"]);
    assert_eq!(db.checkpoint(A).unwrap().cursor(), Some("s1"));
    assert_eq!(db.outstanding(A).unwrap().unwrap().0.payload, op(1).payload);
}

#[test]
fn a_profile_that_is_being_confirmed_is_not_discarded() {
    let root = tempfile::tempdir().unwrap();
    let new = root.path().join("new");
    assert_eq!(Store::discard(&new), Ok(()));
    Store::create(&new, PASS).unwrap();
    let open = Store::unlock(&new, PASS).unwrap();
    assert_eq!(Store::discard(&new), Err(Error::Busy));
    drop(open);
    assert_eq!(Store::discard(&new), Ok(()));
    assert!(!new.exists());
}

#[test]
fn scoped_replay_rollback_and_reset() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("account");
    let _key = Store::create(&dir, PASS).unwrap();
    let mut db = Store::unlock(&dir, PASS).unwrap();
    let a = db.checkpoint(A).unwrap();
    let b = db.checkpoint(B).unwrap();
    let saved = db
        .apply(&a, Page::Complete("one".into()), &[PUT, PUT])
        .unwrap();
    let other = db
        .apply(
            &b,
            Page::Complete("one".into()),
            &[Change::Put {
                id: "7",
                body: "unrelated",
                envelope: &BLANK,
                marks: &NONE,
            }],
        )
        .unwrap();
    assert!(matches!(
        db.apply(&a, Page::Reset, &[]),
        Err(Error::Checkpoint(CheckpointError::StaleResponse))
    ));
    let failed = db.apply(
        &saved,
        Page::Delta("two".into()),
        &[Change::Delete { id: "7" }, Change::Delete { id: "" }],
    );
    assert!(matches!(failed, Err(Error::InvalidInput)));
    assert!(db.checkpoint(A).unwrap() == saved);
    assert_eq!(db.search(A, "aetherprivatecanary").unwrap(), ["7"]);
    db.rebuild_search().unwrap();
    assert!(db.search(B, "aetherprivatecanary").unwrap().is_empty());
    db.enqueue(&saved, &op(1)).unwrap();
    db.enqueue(&other, &op(1)).unwrap();
    let reset = db.apply(&saved, Page::Reset, &[]).unwrap();
    assert_eq!(db.search(A, "aetherprivatecanary").unwrap(), ["7"]);
    assert!(
        db.apply(&reset, Page::Delta("partial".into()), &[])
            .is_err()
    );
    let mid = db
        .apply(
            &reset,
            Page::More("next".into()),
            &[Change::Put {
                id: "9",
                body: "staged",
                envelope: &BLANK,
                marks: &NONE,
            }],
        )
        .unwrap();
    drop(db);
    let mut db = Store::unlock(&dir, PASS).unwrap();
    assert_eq!(db.continuation(A).unwrap().as_deref(), Some("next"));
    assert_eq!(db.search(A, "aetherprivatecanary").unwrap(), ["7"]);
    assert!(db.search(A, "staged").unwrap().is_empty());
    assert!(db.claim(A).unwrap().is_none());
    assert_eq!(
        db.outstanding(A).unwrap().unwrap().1,
        OperationState::Blocked
    );
    db.apply(
        &mid,
        Page::Complete("one".into()),
        &[Change::Put {
            id: "8",
            body: "replacement",
            envelope: &BLANK,
            marks: &NONE,
        }],
    )
    .unwrap();
    assert!(db.search(A, "aetherprivatecanary").unwrap().is_empty());
    assert_eq!(db.search(A, "staged").unwrap(), ["9"]);
    assert!(db.continuation(A).unwrap().is_none());
    // The change waited for the scan.
    assert_eq!(db.claim(A).unwrap().unwrap().id, op(1).id);
    assert_eq!(db.claim(B).unwrap().unwrap().id, op(1).id);
    assert_eq!(db.search(B, "unrelated").unwrap(), ["7"]);
}

#[test]
fn restart_never_reissues_uncertain_work() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("account");
    let _key = Store::create(&dir, PASS).unwrap();
    let mut db = Store::unlock(&dir, PASS).unwrap();
    let base = db.checkpoint(A).unwrap();
    let saved = db.apply(&base, Page::Complete("one".into()), &[]).unwrap();
    db.enqueue(&saved, &op(1)).unwrap();
    db.enqueue(&saved, &op(1)).unwrap();
    db.enqueue(&saved, &op(2)).unwrap();
    assert_eq!(
        db.enqueue(
            &saved,
            &Operation {
                id: op(1).id,
                payload: vec![1]
            }
        ),
        Err(Error::Conflict)
    );
    assert_eq!(db.claim(A).unwrap().unwrap().id, op(1).id);
    drop(db);
    let mut db = Store::unlock(&dir, PASS).unwrap();
    assert!(db.claim(A).unwrap().is_none());
    assert_eq!(
        db.outstanding(A).unwrap().unwrap().1,
        OperationState::Uncertain {
            reads: 0,
            wait: Duration::ZERO
        }
    );
    db.enqueue(&saved, &op(1)).unwrap();
    db.resolve(A, op(1).id).unwrap();
    assert_eq!(db.claim(A).unwrap().unwrap().id, op(2).id);
    db.resolve(A, op(2).id).unwrap();
    assert!(db.outstanding(A).unwrap().is_none());
}

#[test]
fn only_a_write_that_never_left_returns_to_the_queue() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("account");
    let _key = Store::create(&dir, PASS).unwrap();
    let mut db = Store::unlock(&dir, PASS).unwrap();
    let base = db.checkpoint(A).unwrap();
    let saved = db.apply(&base, Page::Complete("one".into()), &[]).unwrap();
    db.enqueue(&saved, &op(1)).unwrap();
    db.enqueue(&saved, &op(2)).unwrap();
    let id = op(1).id;
    assert_eq!(db.release(A, id), Err(Error::Conflict));
    // Released, it is first in line again, also after a later delta.
    assert_eq!(db.claim(A).unwrap().unwrap().id, id);
    let saved = db.apply(&saved, Page::Delta("two".into()), &[]).unwrap();
    db.release(A, id).unwrap();
    assert_eq!(db.release(A, id), Err(Error::Conflict));
    assert_eq!(db.claim(A).unwrap().unwrap().id, id);

    // Spent reads and the wait survive a restart, and reads are never refunded.
    let ms = Duration::from_millis;
    db.save_check(A, id, 1, Duration::from_micros(6_999_001))
        .unwrap();
    drop(db);
    let mut db = Store::unlock(&dir, PASS).unwrap();
    let uncertain = |reads, wait| OperationState::Uncertain { reads, wait };
    assert_eq!(
        db.outstanding(A).unwrap().unwrap().1,
        uncertain(1, ms(7_000))
    );
    assert_eq!(db.save_check(A, id, 0, ms(0)), Err(Error::Conflict));
    assert_eq!(db.save_check(B, id, 2, ms(0)), Err(Error::Conflict));
    assert_eq!(db.save_check(A, op(2).id, 1, ms(0)), Err(Error::Conflict));
    // A checked write may have left, so it cannot be sent again.
    assert_eq!(db.release(A, id), Err(Error::Conflict));
    assert!(db.claim(A).unwrap().is_none());
    db.resolve(A, id).unwrap();
    assert_eq!(db.save_check(A, id, 2, ms(0)), Err(Error::Conflict));

    // A reset while the write was out invalidates what the intent was based on.
    assert_eq!(db.claim(A).unwrap().unwrap().id, op(2).id);
    db.apply(&saved, Page::Reset, &[]).unwrap();
    db.release(A, op(2).id).unwrap();
    assert_eq!(
        db.outstanding(A).unwrap().unwrap().1,
        OperationState::Blocked
    );
    assert!(db.claim(A).unwrap().is_none());
}

#[test]
fn a_refused_change_leaves_the_queue_and_stays_listed() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("account");
    let _key = Store::create(&dir, PASS).unwrap();
    let mut db = Store::unlock(&dir, PASS).unwrap();
    let base = db.checkpoint(A).unwrap();
    let saved = db.apply(&base, Page::Complete("one".into()), &[]).unwrap();
    let all = [
        Refusal::Conflict,
        Refusal::Forbidden,
        Refusal::Gone,
        Refusal::Invalid,
        Refusal::Unsupported,
        Refusal::Unconfirmed,
    ];
    for (n, why) in (1..).zip(all) {
        db.enqueue(&saved, &op(n)).unwrap();
        // Only a claimed change has an outcome.
        assert_eq!(db.refuse(A, op(n).id, why), Err(Error::Conflict));
        // The one refused before does not hold this one up.
        assert_eq!(db.claim(A).unwrap().unwrap().id, op(n).id);
        db.refuse(A, op(n).id, why).unwrap();
    }
    drop(db);
    let mut db = Store::unlock(&dir, PASS).unwrap();
    assert!(db.outstanding(A).unwrap().is_none());
    assert_eq!(db.release(A, op(1).id), Err(Error::Conflict));
    let listed: Vec<_> = db.refused(A).unwrap().iter().map(|r| r.1).collect();
    assert_eq!(listed, all);
    assert!(db.refused(B).unwrap().is_empty());
    db.enqueue(&saved, &op(7)).unwrap();
    assert_eq!(db.given_up(A.account), Ok(6));
    assert_eq!(db.given_up(B.account), Ok(0));
    // A refused change was not confirmed.
    assert_eq!(db.resolve(A, op(1).id), Err(Error::Conflict));
    db.dismiss(1).unwrap();
    assert_eq!(db.given_up(A.account), Ok(5));
    assert_eq!(db.claim(A).unwrap().unwrap().id, op(7).id);
}

#[test]
fn a_folder_keeps_its_scope() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("account");
    let _key = Store::create(&dir, PASS).unwrap();
    let mut db = Store::unlock(&dir, PASS).unwrap();
    assert_eq!(db.bind(2, ""), Err(Error::InvalidInput));
    // B is a scope without a folder, as the synthetic accounts have.
    let base = db.checkpoint(B).unwrap();
    db.apply(&base, Page::Complete("one".into()), &[PUT])
        .unwrap();
    let inbox = db.bind(2, "INBOX").unwrap();
    let sent = db.bind(2, "Sent").unwrap();
    assert_eq!((inbox.id, sent.id), (8, 9));
    assert_eq!(db.bind(3, "INBOX").unwrap(), Scope { account: 3, id: 1 });
    // Binding is no sync progress, and syncing keeps the binding.
    let base = db.checkpoint(inbox).unwrap();
    assert!(base == aether_core::Checkpoint::new(inbox));
    db.apply(&base, Page::Complete("one".into()), &[PUT])
        .unwrap();
    drop(db);
    let mut db = Store::unlock(&dir, PASS).unwrap();
    assert_eq!(db.bind(2, "INBOX").unwrap(), inbox);
    let folders = [(inbox, "INBOX".to_owned()), (sent, "Sent".to_owned())];
    assert_eq!(db.bound(2).unwrap(), folders);
    assert_eq!(db.checkpoint(inbox).unwrap().cursor(), Some("one"));
}

#[test]
fn outbox_survives_restart_without_plaintext() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("account");
    let _key = Store::create(&dir, PASS).unwrap();
    let mut db = Store::unlock(&dir, PASS).unwrap();
    let to = "aetherrecipientcanary@example.test";
    let out = Outgoing {
        id: [9; 16],
        sender: "aethersendercanary@example.test",
        recipients: &[to],
        message: b"Subject: aethersubjectcanary\r\n\r\naetherbodycanary\r\n",
    };
    db.queue(1, &out, 0).unwrap();
    let account = Account {
        address: "aetheraddresscanary@example.test".into(),
        secret: Zeroizing::new("aetherpasswordcanary".into()),
        token: false,
        servers: Servers::Smtp(Server {
            host: "aetherhostcanary.example.test".into(),
            port: 465,
            starttls: false,
            user: "aetherusercanary".into(),
        }),
    };
    db.add_account(&account).unwrap();
    let attempt = db.claim_submission(1, 0).unwrap().unwrap();
    let ok = Reply {
        code: 250,
        enhanced: Some((2, 1, 5)),
    };
    db.begin_content(&attempt, &[(to, ok)], 60).unwrap();
    // The process stops after the acknowledgement, so the content may have left.
    drop(db);
    for file in fs::read_dir(&dir).unwrap() {
        let data = fs::read(file.unwrap().path()).unwrap();
        for needle in [
            "aetherrecipientcanary",
            "aethersendercanary",
            "aethersubjectcanary",
            "aetherbodycanary",
            "aetheraddresscanary",
            "aetherhostcanary",
            "aetherusercanary",
            "aetherpasswordcanary",
        ] {
            assert!(!data.windows(needle.len()).any(|s| s == needle.as_bytes()));
        }
    }
    let mut db = Store::unlock(&dir, PASS).unwrap();
    assert_eq!(
        db.outbox(1).unwrap()[0].recipients[0].state,
        RecipientState::Unknown
    );
    assert!(db.claim_submission(1, 1_000).unwrap().is_none());
}

#[test]
fn refuse_other_versions_and_symlinked_profiles() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("profile");
    let key = Store::create(&path, PASS).unwrap();
    let alias = tmp.path().join("alias");
    std::os::unix::fs::symlink(&path, &alias).unwrap();
    assert!(matches!(
        Store::unlock(&alias, PASS),
        Err(Error::UnsafeProfile)
    ));

    // v1 to v5 profiles are refused, not migrated (ADR-0006 to ADR-0010). Future versions too.
    // ADR-0011 migrates v6, ADR-0022 v7 and v8, ADR-0026 v9, and ADR-0034 v10.
    let file = path.join("profile.db");
    for version in [1, 2, 3, 4, 5, 12] {
        let db = rusqlite::Connection::open(&file).unwrap();
        db.key(Some("main"), key.expose(), false).unwrap();
        db.pragma_update(None, "user_version", version).unwrap();
        drop(db);
        let before = fs::read(&file).unwrap();
        assert!(matches!(
            Store::unlock(&path, PASS),
            Err(Error::UnsupportedSchema)
        ));
        assert_eq!(fs::read(&file).unwrap(), before);
    }
}

/// Every row of the tables that hold user data, and the schema without its spacing and comments.
fn dump(db: &rusqlite::Connection) -> (BTreeSet<String>, Vec<String>) {
    let list = |sql: &str| -> Vec<String> {
        let mut stmt = db.prepare(sql).unwrap();
        let rows = stmt.query_map([], |r| r.get(0)).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    };
    let schema = list("SELECT sql FROM sqlite_schema WHERE sql IS NOT NULL");
    let schema = schema.iter().map(|sql| {
        let lines = sql.lines().map(|line| line.split("--").next().unwrap());
        let sql: String = lines.collect();
        sql.replace([' ', '"'], "")
    });
    let mut rows = Vec::new();
    for table in list("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name") {
        // SQLite's own tables for the search index differ with every rebuild.
        if table.starts_with("search") {
            continue;
        }
        let mut stmt = db.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let width = stmt.column_count();
        let mut found = stmt.query([]).unwrap();
        while let Some(row) = found.next().unwrap() {
            let values = (0..width).map(|i| row.get::<_, rusqlite::types::Value>(i).unwrap());
            rows.push(format!("{table} {:?}", values.collect::<Vec<_>>()));
        }
    }
    (schema.collect(), rows)
}

#[test]
fn a_v6_profile_is_upgraded_and_can_go_back() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("profile");
    let key = Store::create(&dir, PASS).unwrap();
    let file = dir.join("profile.db");
    let open = |path: &std::path::Path| {
        let db = rusqlite::Connection::open(path).unwrap();
        db.key(Some("main"), key.expose(), false).unwrap();
        db
    };
    let version = |db: &rusqlite::Connection| -> i64 {
        db.query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap()
    };
    let (fresh, _) = dump(&open(&file));

    // Rows as v6 wrote them. Account 5 was removed, so 6 is the next id.
    fs::remove_file(&file).unwrap();
    let old = open(&file);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    old.execute_batch(include_str!("schema-v6.sql")).unwrap();
    old.pragma_update(None, "journal_mode", "WAL").unwrap();
    old.execute_batch(
        "INSERT INTO account VALUES
            (3,'a@example.test','smtp.example.test',465,0,'a','synthetic a'),
            (4,'b@example.test','localhost',587,1,'bee','synthetic b');
        UPDATE sqlite_sequence SET seq=5 WHERE name='account';
        INSERT INTO pause VALUES(x'0000000000000001',60000), (x'0000000000000003',NULL),
            (x'0000000000000004',9223372036854775807);
        INSERT INTO scope VALUES(x'0000000000000003',x'0000000000000001',x'0000000000000002',
            'cursor',NULL,1,1,'INBOX');
        INSERT INTO message VALUES(1,x'0000000000000003',x'0000000000000001','m1','seen','',1,
            9223372036854775807);
        INSERT INTO message_text VALUES(1,'aethermigrated words');
        INSERT INTO intent VALUES(1,x'0000000000000003',x'0000000000000001',
            x'01010101010101010101010101010101',x'0102','uncertain',1,2,3000,NULL);
        INSERT INTO submission VALUES(1,x'0000000000000003',x'02020202020202020202020202020202',
            'a@example.test','idle',1);
        INSERT INTO submission_chunk VALUES(1,0,x'0304');
        INSERT INTO submission_recipient VALUES(1,'to@example.test','deferred',1,99,0,451,NULL),
            (1,'you@example.test','queued',0,99,0,NULL,NULL),
            (1,'zoe@example.test','accepted',1,99,0,250,NULL);",
    )
    .unwrap();
    let before = dump(&old);

    // What cannot be copied or changed stays v6 and usable.
    let staging = dir.join("profile.v6.new");
    fs::create_dir(&staging).unwrap();
    // As after a crash: closing would move the write-ahead log into the file.
    let log = dir.join("profile.db-wal");
    let crashed = [&file, &log].map(|path| fs::read(path).unwrap());
    drop(old);
    fs::write(&file, &crashed[0]).unwrap();
    fs::write(&log, &crashed[1]).unwrap();
    assert!(Store::unlock(&dir, PASS).is_err());
    fs::remove_dir(&staging).unwrap();
    let old = open(&file);
    old.execute_batch("CREATE TABLE pause_v6(a)").unwrap();
    drop(old);
    assert!(Store::unlock(&dir, PASS).is_err());
    let old = open(&file);
    assert_eq!(version(&old), 6);
    old.execute_batch("DROP TABLE pause_v6").unwrap();
    assert!(dump(&old) == before);
    drop(old);

    // In the copy, mail that waits is marked, so that nothing is sent twice after going back.
    let mut marked = before.clone();
    for row in &mut marked.1 {
        if row.starts_with("submission_recipient ") {
            *row = row
                .replace("deferred", "unknown")
                .replace("queued", "unknown");
        }
    }
    assert_ne!(marked, before);

    // The second round restores the copy that the first one kept.
    let backup = dir.join("profile.v6.db");
    for round in 0..2 {
        let db = Store::unlock(&dir, PASS).unwrap();
        let accounts: Vec<_> = db.accounts().unwrap();
        let accounts = accounts.iter().map(|(id, account)| {
            let Servers::Smtp(smtp) = &account.servers else {
                panic!("not an SMTP account");
            };
            let Server {
                host,
                port,
                starttls,
                user,
            } = smtp;
            let (address, secret, token) = (&account.address, &*account.secret, account.token);
            format!("{id} {address} {host} {port} {starttls} {user} {secret} {token}")
        });
        assert_eq!(
            accounts.collect::<Vec<_>>(),
            [
                "3 a@example.test smtp.example.test 465 false a synthetic a false",
                "4 b@example.test localhost 587 true bee synthetic b false",
            ],
            "{round}"
        );
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        for (account, wait) in [(1, 60), (3, 15 * 60), (4, 24 * 60 * 60)] {
            let left = db.pause(account, now).unwrap().unwrap();
            let longest = Duration::from_secs(wait);
            assert!(left <= longest && left > longest - Duration::from_secs(30));
        }
        assert_eq!(db.outbox(3).unwrap()[0].recipients[0].attempts, 1);
        // v6 kept no sender or date, so the mail is fetched again.
        let inbox = Scope { account: 3, id: 1 };
        assert_eq!(db.search(inbox, "aethermigrated"), Ok(Vec::new()));
        assert_eq!(db.checkpoint(inbox).unwrap().cursor(), None);
        drop(db);
        assert!(!staging.exists());

        let new = open(&file);
        let (schema, rows) = dump(&new);
        assert_eq!(schema, fresh);
        let same = |rows: &[String]| -> Vec<String> {
            let changed = [
                "account ",
                "server ",
                "pause ",
                "message",
                "scope ",
                "submission ",
            ];
            let kept = rows
                .iter()
                .filter(|row| !changed.iter().any(|t| row.starts_with(t)));
            kept.cloned().collect()
        };
        let kept = if round == 0 { &before } else { &marked };
        assert_eq!(same(&rows), same(&kept.1));
        drop(new);
        let copy = open(&backup);
        assert_eq!(version(&copy), 6);
        assert!(dump(&copy) == marked);
        drop(copy);
        let mut db = Store::unlock(&dir, PASS).unwrap();
        let attempt = db.claim_submission(3, 1 << 40).unwrap();
        assert_eq!(attempt.is_some(), round == 0);
        drop(db);
        fs::copy(&backup, &file).unwrap();
    }
    let mut db = Store::recover(&dir, key.expose(), "another synthetic passphrase").unwrap();
    assert_eq!(db.remove_account("a@example.test"), Err(Error::Conflict));
    assert!(backup.exists());
    assert_eq!(db.remove_account("b@example.test"), Ok(true));
    assert!(!backup.exists());
    let account = Account {
        address: "c@example.test".into(),
        secret: Zeroizing::new("synthetic c".into()),
        token: true,
        servers: Servers::Jmap(Server {
            host: "localhost".into(),
            port: 443,
            starttls: false,
            user: "c".into(),
        }),
    };
    assert_eq!(db.add_account(&account), Ok(6));
}

#[test]
fn the_copy_of_a_migration_goes_after_a_week_or_with_an_old_secret() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("profile");
    let key = Store::create(&dir, PASS).unwrap();
    let [copy, other] = ["profile.v6.db", "profile.v8.db"].map(|name| dir.join(name));
    let hour = Duration::from_secs(60 * 60);
    let now = SystemTime::now();
    for (made, stays) in [
        (now, true),
        (now - 167 * hour, true),
        (now - 168 * hour, false),
        // The clock was wrong when it was made.
        (now + hour, false),
    ] {
        fs::write(&copy, "old").unwrap();
        let file = fs::File::options().write(true).open(&copy).unwrap();
        file.set_modified(made).unwrap();
        drop(Store::unlock(&dir, PASS).unwrap());
        assert_eq!(copy.exists(), stays, "{made:?}");
    }
    fs::write(&other, "old").unwrap();

    let secret = |db: &Store| db.accounts().unwrap()[0].1.secret.to_string();
    let mut db = Store::unlock(&dir, PASS).unwrap();
    let account = Account {
        address: "a@example.test".into(),
        secret: Zeroizing::new("synthetic a".into()),
        token: false,
        servers: Servers::Smtp(Server {
            host: "localhost".into(),
            port: 465,
            starttls: false,
            user: "a".into(),
        }),
    };
    db.add_account(&account).unwrap();
    fs::write(&copy, "old").unwrap();
    assert_eq!(db.set_secret("b@example.test", "synthetic b"), Ok(false));
    assert_eq!(db.remove_account("b@example.test"), Ok(false));
    assert!(copy.exists() && other.exists());
    assert_eq!(db.set_secret("a@example.test", "synthetic b"), Ok(true));
    assert!(!copy.exists() && !other.exists());

    // What cannot be deleted stops the change, but not an unlock.
    fs::create_dir(&copy).unwrap();
    let old = now - 200 * hour;
    fs::File::open(&copy).unwrap().set_modified(old).unwrap();
    assert!(db.set_secret("a@example.test", "synthetic c").is_err());
    assert!(db.remove_account("a@example.test").is_err());
    drop(db);
    let mut db = Store::recover(&dir, key.expose(), PASS).unwrap();
    assert_eq!(secret(&db), "synthetic b");
    fs::remove_dir(&copy).unwrap();
    fs::write(&copy, "old").unwrap();
    assert_eq!(db.remove_account("a@example.test"), Ok(true));
    assert!(!copy.exists());
}

/// Measurement, not a pass criterion: a pending lock waits for the current transaction.
#[test]
#[ignore = "measurement, run with --release --ignored --nocapture"]
fn page_and_publish_commit_time() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("profile");
    let _code = Store::create(&dir, PASS).unwrap();
    let mut db = Store::unlock(&dir, PASS).unwrap();
    for (id, count) in [(1, 50), (2, 125), (3, 500)] {
        let scope = Scope { account: 1, id };
        let mut pages = Vec::new();
        for page in 0..20 {
            let items: Vec<_> = (0..count)
                .map(|item| {
                    let words = (0..1400)
                        .map(|w| format!("w{:x} ", (w * 7919 + item * 31 + page * 977) % 50_000));
                    let mut body: String = words.collect();
                    body.truncate(8192);
                    (format!("{page}-{item}"), body)
                })
                .collect();
            let changes: Vec<_> = items
                .iter()
                .map(|(id, body)| Change::Put {
                    id,
                    body,
                    envelope: &BLANK,
                    marks: &NONE,
                })
                .collect();
            let base = db.checkpoint(scope).unwrap();
            let start = std::time::Instant::now();
            db.apply(&base, Page::More(page.to_string()), &changes)
                .unwrap();
            pages.push(start.elapsed());
        }
        let base = db.checkpoint(scope).unwrap();
        let start = std::time::Instant::now();
        db.apply(&base, Page::Complete("done".into()), &[]).unwrap();
        let publish = start.elapsed();
        let base = db.checkpoint(scope).unwrap();
        let base = db.apply(&base, Page::Reset, &[]).unwrap();
        let start = std::time::Instant::now();
        db.apply(&base, Page::Complete("empty".into()), &[])
            .unwrap();
        let replace = start.elapsed();
        pages.sort();
        println!(
            "{count} x 8 KiB: median {:?} max {:?}, publish {} messages {publish:?}, remove them {replace:?}",
            (pages[9] + pages[10]) / 2,
            pages[19],
            count * 20
        );
    }
}

#[test]
fn an_older_profile_loses_only_its_synced_mail() {
    for from in [7, 8] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let key = Store::create(&dir, PASS).unwrap();
        let file = dir.join("profile.db");
        let open = |path: &std::path::Path| {
            let db = rusqlite::Connection::open(path).unwrap();
            db.key(Some("main"), key.expose(), false).unwrap();
            db
        };
        let (fresh, _) = dump(&open(&file));
        fs::remove_file(&file).unwrap();
        let old = open(&file);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        old.execute_batch(include_str!("schema-v6.sql")).unwrap();
        old.execute_batch(include_str!("../src/migrate-v7.sql"))
            .unwrap();
        if from == 8 {
            old.execute_batch("DROP TABLE search; DROP TABLE message_text; DROP TABLE message;")
                .unwrap();
            old.execute_batch(include_str!("mail-v8.sql")).unwrap();
        }
        old.execute_batch(
            "INSERT INTO account VALUES(3,'a@example.test','synthetic a',0);
            INSERT INTO server VALUES(3,'smtp','localhost',465,0,'a');
            INSERT INTO scope VALUES(x'0000000000000003',x'0000000000000001',x'0000000000000009',
                'cursor',NULL,4,5,'INBOX');
            INSERT INTO intent VALUES
                (1,x'0000000000000003',x'0000000000000001',x'01010101010101010101010101010101',
                    x'0102','pending',5,0,0,NULL),
                (2,x'0000000000000003',x'0000000000000001',x'02020202020202020202020202020202',
                    x'0102','refused',5,0,0,'gone'),
                (3,x'0000000000000003',x'0000000000000001',x'03030303030303030303030303030303',
                    CAST('>nowhere m1' AS BLOB),'pending',5,0,0,NULL),
                (4,x'0000000000000003',x'0000000000000001',x'04040404040404040404040404040404',
                    CAST('>trash m2' AS BLOB),'uncertain',5,1,0,NULL);
            INSERT INTO submission VALUES(1,x'0000000000000003',
                x'02020202020202020202020202020202','a@example.test','idle',1);
            INSERT INTO submission_chunk VALUES(1,0,x'0304');
            INSERT INTO submission_recipient VALUES(1,'to@example.test','queued',0,99,0,NULL,NULL);
            CREATE TABLE content(a);",
        )
        .unwrap();
        old.execute_batch(if from == 8 {
            "INSERT INTO mailbox VALUES(1,x'0000000000000003',x'0000000000000001','','Inbox','inbox');
            INSERT INTO message VALUES(1,x'0000000000000003',x'0000000000000001','m1','seen','',1,5,
                0,'','aethermigrated');"
        } else {
            "INSERT INTO message VALUES(1,x'0000000000000003',x'0000000000000001','m1','seen','',1,5);"
        })
        .unwrap();
        old.execute_batch("INSERT INTO message_text VALUES(1,'aethermigrated words');")
            .unwrap();
        let before = dump(&old);
        drop(old);

        // One that fails changes nothing.
        assert!(Store::unlock(&dir, PASS).is_err());
        let old = open(&file);
        assert!(dump(&old) == before);
        old.execute_batch("DROP TABLE content").unwrap();
        drop(old);

        let mut db = Store::unlock(&dir, PASS).unwrap();
        let inbox = db.bind(3, "INBOX").unwrap();
        assert_eq!(inbox, Scope { account: 3, id: 1 });
        let base = db.checkpoint(inbox).unwrap();
        assert_eq!((base.revision(), base.cursor()), (9, None));
        assert_eq!(db.search(inbox, "aethermigrated"), Ok(Vec::new()));
        let (change, state) = db.outstanding(inbox).unwrap().unwrap();
        assert_eq!((change.id, state), ([1; 16], OperationState::Blocked));
        assert_eq!(db.refused(inbox).unwrap().len(), 1);
        // The mail comes back, and the outgoing mail was never touched.
        db.apply(&base, Page::Complete("new".into()), &[PUT])
            .unwrap();
        assert_eq!(
            db.search(inbox, "aetherprivatecanary"),
            Ok(vec!["7".into()])
        );
        assert!(db.claim_submission(3, 1 << 40).unwrap().is_some());
        drop(db);
        let (schema, rows) = dump(&open(&file));
        assert_eq!(schema, fresh);
        let kept = |rows: &[String]| -> Vec<String> {
            let same = ["server ", "submission_chunk "];
            let rows = rows
                .iter()
                .filter(|row| same.iter().any(|t| row.starts_with(t)));
            rows.cloned().collect()
        };
        assert_eq!(kept(&rows), kept(&before.1));

        // Going back sends no mail and moves or deletes none, but still changes flags.
        let copy = open(&dir.join(format!("profile.v{from}.db")));
        let list = |sql: &str| -> Vec<String> {
            let mut stmt = copy.prepare(sql).unwrap();
            let rows = stmt.query_map([], |r| r.get(0)).unwrap();
            rows.collect::<Result<_, _>>().unwrap()
        };
        assert_eq!(
            list("SELECT state||ifnull(refusal,'') FROM intent ORDER BY seq"),
            [
                "pending",
                "refusedgone",
                "refusedconflict",
                "refusedunconfirmed"
            ]
        );
        assert_eq!(list("SELECT state FROM submission_recipient"), ["unknown"]);
        assert_eq!(
            list("SELECT body FROM message_text"),
            ["aethermigrated words"]
        );
        assert!(!dir.join(format!("profile.v{from}.new")).exists());
    }
}

#[test]
fn a_v9_profile_keeps_all_its_mail() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("profile");
    let key = Store::create(&dir, PASS).unwrap();
    let file = dir.join("profile.db");
    let open = |path: &std::path::Path| {
        let db = rusqlite::Connection::open(path).unwrap();
        db.key(Some("main"), key.expose(), false).unwrap();
        db
    };
    let (fresh, _) = dump(&open(&file));
    fs::remove_file(&file).unwrap();
    let old = open(&file);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    // Unchanged since v9.
    old.execute_batch(include_str!("../src/schema.sql"))
        .unwrap();
    old.execute_batch(include_str!("../src/mail.sql")).unwrap();
    old.execute_batch(
        "INSERT INTO account VALUES(3,'a@example.test','synthetic a',0);
        INSERT INTO server VALUES(3,'imap','localhost',993,0,'a'),(3,'smtp','smtp.gmail.com',465,0,'a');
        INSERT INTO scope VALUES(x'0000000000000003',x'0000000000000001',x'0000000000000009',
            'cursor',NULL,4,4,'INBOX');
        INSERT INTO mailbox VALUES(1,x'0000000000000003',x'0000000000000001','','Inbox','inbox');
        INSERT INTO message VALUES(1,x'0000000000000003',x'0000000000000001','m1','','',1,5,
            10,'Zoe','aethermigrated',1);
        INSERT INTO message_text VALUES(1,'listed');
        INSERT INTO content VALUES(1,x'0000000000000003',x'0000000000000001','m1','Zoe','whole',0,0);
        INSERT INTO submission VALUES(1,x'0000000000000003',
            x'02020202020202020202020202020202','a@example.test','idle',1);
        INSERT INTO submission_chunk VALUES(1,0,x'0304');
        INSERT INTO submission_recipient VALUES(1,'to@example.test','queued',0,99,0,NULL,NULL);
        CREATE TABLE draft(a);",
    )
    .unwrap();
    let before = dump(&old);
    drop(old);

    // One that fails changes nothing.
    assert!(Store::unlock(&dir, PASS).is_err());
    let old = open(&file);
    assert!(dump(&old) == before);
    old.execute_batch("DROP TABLE draft").unwrap();
    drop(old);

    let (mut db, reader) = Store::unlock_for_reading(&dir, PASS).unwrap();
    let inbox = db.bind(3, "INBOX").unwrap();
    assert_eq!(db.checkpoint(inbox).unwrap().cursor(), Some("cursor"));
    assert_eq!(reader.text(1).unwrap().unwrap().text, "whole");
    let sender = db.senders().unwrap().remove(0);
    assert_eq!((&*sender.name, sender.copies), ("", Some(false)));
    // What a reply needs was not kept, and is fetched again when it is asked for.
    assert_eq!(reader.origin(1), Ok(None));
    assert_eq!(db.lacking(inbox, "m1"), Ok(Some("INBOX".into())));
    assert!(db.claim_submission(3, 1 << 40).unwrap().is_some());
    // The reader has to go first.
    drop(reader);
    drop(db);
    assert_eq!(dump(&open(&file)).0, fresh);

    // Going back sends no mail.
    let copy = open(&dir.join("profile.v9.db"));
    let state = "SELECT state FROM submission_recipient";
    let state: String = copy.query_row(state, [], |r| r.get(0)).unwrap();
    assert_eq!(state, "unknown");
}

#[test]
fn a_v10_profile_keeps_everything_and_can_go_back() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("profile");
    let key = Store::create(&dir, PASS).unwrap();
    let file = dir.join("profile.db");
    let open = |path: &std::path::Path| {
        let db = rusqlite::Connection::open(path).unwrap();
        db.key(Some("main"), key.expose(), false).unwrap();
        db
    };
    let (fresh, _) = dump(&open(&file));
    fs::remove_file(&file).unwrap();
    let old = open(&file);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    // Unchanged since v10.
    for part in [
        include_str!("../src/schema.sql"),
        include_str!("../src/mail.sql"),
        include_str!("../src/writing.sql"),
    ] {
        old.execute_batch(part).unwrap();
    }
    old.execute_batch(
        "INSERT INTO account VALUES(3,'a@example.test','synthetic a',0,'Ann',1);
        INSERT INTO server VALUES(3,'imap','localhost',993,0,'a'),(3,'smtp','localhost',465,0,'a');
        INSERT INTO scope VALUES(x'0000000000000003',x'0000000000000001',x'0000000000000009',
            'cursor',NULL,4,4,'INBOX');
        INSERT INTO message VALUES(1,x'0000000000000003',x'0000000000000001','m1','','',1,5,
            10,'Zoe','aethermigrated',1);
        INSERT INTO intent VALUES(1,x'0000000000000003',x'0000000000000001',
            x'01010101010101010101010101010101',x'3E02','pending',4,0,0,NULL);
        INSERT INTO submission VALUES(1,x'0000000000000003',
            x'02020202020202020202020202020202','a@example.test','idle',1,'wanted',0);
        INSERT INTO submission_chunk VALUES(1,0,x'0304');
        INSERT INTO submission_recipient VALUES(1,'to@example.test','accepted',1,99,0,250,NULL),
            (1,'you@example.test','queued',0,99,0,NULL,NULL);
        INSERT INTO draft VALUES(1,x'0000000000000003',2,5,NULL,NULL,'to','','','hi','words','','');
        INSERT INTO draft_file VALUES(1,1,'a.txt','text/plain',2);
        INSERT INTO draft_chunk VALUES(1,0,x'0506');
        CREATE TABLE event(a);",
    )
    .unwrap();
    let before = dump(&old);
    drop(old);

    // One that fails changes nothing.
    assert!(Store::unlock(&dir, PASS).is_err());
    let old = open(&file);
    assert!(dump(&old) == before);
    old.execute_batch("DROP TABLE event").unwrap();
    let before = dump(&old);
    drop(old);

    drop(Store::unlock(&dir, PASS).unwrap());
    let (schema, rows) = dump(&open(&file));
    assert_eq!(schema, fresh);
    assert_eq!(rows, before.1);
    let mut db = Store::unlock(&dir, PASS).unwrap();
    let calendar = Calendar {
        name: "Work".into(),
        link: Zeroizing::new("https://calendar.example.test/a.ics".into()),
        checked: None,
    };
    assert_eq!(db.add_calendar(&calendar), Ok(1));
    drop(db);

    // Going back sends nothing, moves nothing and files no second copy.
    let copy = dir.join("profile.v10.db");
    let (schema, rows) = dump(&open(&copy));
    assert_eq!(schema, before.0);
    let mut marked = before.1.clone();
    for row in &mut marked {
        for (table, was, is) in [
            ("submission ", "wanted", "failed"),
            ("submission_recipient ", "queued", "unknown"),
            ("intent ", "\"pending\"", "\"refused\""),
            ("intent ", "Null]", "Text(\"conflict\")]"),
        ] {
            if row.starts_with(table) {
                *row = row.replace(was, is);
            }
        }
    }
    assert_eq!(rows, marked);
}
