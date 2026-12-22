//! W9: ways to replace a folder's inventory after a full rescan. Synthetic data only.
//!
//! A row is visible in generation V when born <= V <= seen. A rescan uses a new
//! generation, so publishing only moves the scope's `visible` pointer.
#![cfg(feature = "cipher")]
use rusqlite::{Connection, params};
use std::{
    collections::BTreeSet,
    path::Path,
    time::{Duration, Instant},
};

const PAGE: usize = 125;

#[derive(Clone, Copy)]
struct Plan {
    /// Keep rows whose body is unchanged instead of indexing them again.
    keep: bool,
    /// Publish first, then delete old rows in batches of PAGE.
    batched: bool,
    contentless: bool,
}

fn open(path: &Path, contentless: bool) -> Connection {
    let db = Connection::open(path).unwrap();
    db.execute_batch("PRAGMA key='synthetic';").unwrap();
    let mode: String = db
        .query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    let (table, delete) = if contentless {
        (
            "content='', contentless_delete=1",
            "DELETE FROM search WHERE rowid=old.id;",
        )
    } else {
        (
            "content=message, content_rowid=id",
            "INSERT INTO search(search,rowid,body) VALUES('delete',old.id,old.body);",
        )
    };
    db.execute_batch(&format!(
        "PRAGMA synchronous=FULL; PRAGMA temp_store=MEMORY;
        CREATE TABLE scope(id INTEGER PRIMARY KEY, visible INTEGER NOT NULL);
        INSERT INTO scope VALUES(1,0);
        CREATE TABLE message(id INTEGER PRIMARY KEY, scope INTEGER NOT NULL,
            remote_id TEXT NOT NULL, body TEXT NOT NULL,
            born INTEGER NOT NULL, seen INTEGER NOT NULL,
            UNIQUE(scope,remote_id,born)) STRICT;
        CREATE INDEX dead ON message(scope,seen);
        CREATE VIRTUAL TABLE search USING fts5(body, {table});
        CREATE TRIGGER add_message AFTER INSERT ON message BEGIN
            INSERT INTO search(rowid,body) VALUES(new.id,new.body); END;
        CREATE TRIGGER remove_message AFTER DELETE ON message BEGIN {delete} END;"
    ))
    .unwrap();
    db
}

type Mail = (String, String);

/// Undo what this scan, or an abandoned one, recorded for an ID. `body` is spared.
fn unstage(db: &Connection, id: &str, body: Option<&str>) {
    db.prepare(
        "DELETE FROM message WHERE scope=1 AND remote_id=?1 AND body IS NOT ?2
         AND born>(SELECT visible FROM scope WHERE id=1)",
    )
    .unwrap()
    .execute(params![id, body])
    .unwrap();
    // Unary + keeps the cleanup index out of both per-ID updates.
    db.prepare(
        "UPDATE message SET seen=(SELECT visible FROM scope WHERE id=1)
         WHERE scope=1 AND remote_id=?1 AND body IS NOT ?2
         AND +seen>(SELECT visible FROM scope WHERE id=1)",
    )
    .unwrap()
    .execute(params![id, body])
    .unwrap();
}

fn put(db: &Connection, generation: i64, id: &str, body: &str, keep: bool) {
    if keep {
        unstage(db, id, Some(body));
        // Rows with seen < visible are dead. Marking one would revive it early.
        let kept = db
            .prepare(
                "UPDATE message SET seen=?1 WHERE scope=1 AND remote_id=?2 AND body=?3
                 AND +seen>=(SELECT visible FROM scope WHERE id=1)",
            )
            .unwrap()
            .execute(params![generation, id, body])
            .unwrap();
        assert!(kept <= 1);
        if kept == 1 {
            return;
        }
    }
    db.prepare("INSERT INTO message(scope,remote_id,body,born,seen) VALUES(1,?1,?2,?3,?3)")
        .unwrap()
        .execute(params![id, body, generation])
        .unwrap();
}

fn stage(db: &mut Connection, generation: i64, page: &[Mail], keep: bool) {
    let tx = db.transaction().unwrap();
    for (id, body) in page {
        put(&tx, generation, id, body, keep);
    }
    tx.commit().unwrap();
}

fn publish(db: &mut Connection, generation: i64, batched: bool) {
    let tx = db.transaction().unwrap();
    tx.execute("UPDATE scope SET visible=? WHERE id=1", [generation])
        .unwrap();
    if !batched {
        tx.execute("DELETE FROM message WHERE scope=1 AND seen<?", [generation])
            .unwrap();
    }
    tx.commit().unwrap();
}

/// One batch. Returns false when nothing is left.
fn clean(db: &Connection, generation: i64, batch: usize) -> bool {
    db.prepare(
        "DELETE FROM message WHERE id IN
            (SELECT id FROM message WHERE scope=1 AND seen<? LIMIT ?)",
    )
    .unwrap()
    .execute(params![generation, batch as i64])
    .unwrap()
        > 0
}

fn visible(db: &Connection) -> BTreeSet<Mail> {
    db.prepare(
        "SELECT remote_id,body FROM message m JOIN scope s ON s.id=m.scope
         WHERE born<=visible AND seen>=visible",
    )
    .unwrap()
    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn search(db: &Connection, word: &str) -> Vec<String> {
    db.prepare(
        "SELECT remote_id FROM search JOIN message m ON m.id=search.rowid
         JOIN scope s ON s.id=m.scope
         WHERE search MATCH ? AND born<=visible AND seen>=visible ORDER BY m.id LIMIT 100",
    )
    .unwrap()
    .query_map([word], |r| r.get(0))
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn mail(id: &str, body: &str) -> Mail {
    (id.into(), body.into())
}

#[test]
fn readers_see_one_complete_inventory_at_every_step() {
    for contentless in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let mut db = open(&tmp.path().join("t.db"), contentless);
        let old = [mail("a", "apple"), mail("b", "berry"), mail("c", "cherry")];
        stage(&mut db, 1, &old, true);
        assert!(visible(&db).is_empty());
        publish(&mut db, 1, true);
        let first: BTreeSet<_> = old.iter().cloned().collect();
        assert_eq!(visible(&db), first);

        // Abandoned scan: keeps a, changes b, adds d, never reaches c.
        let partial = [mail("a", "apple"), mail("b", "banana"), mail("d", "date")];
        stage(&mut db, 2, &partial, true);
        assert_eq!(visible(&db), first);
        assert_eq!(search(&db, "berry"), ["b"]);
        assert!(search(&db, "banana OR date").is_empty());

        // The next scan needs a fresh generation. It drops a and d, reverts b.
        let new = [mail("b", "berry"), mail("c", "citrus")];
        stage(&mut db, 3, &new, true);
        assert_eq!(visible(&db), first);
        publish(&mut db, 3, true);
        let second: BTreeSet<_> = new.iter().cloned().collect();
        loop {
            assert_eq!(visible(&db), second);
            assert_eq!(search(&db, "berry OR citrus").len(), 2);
            assert!(search(&db, "apple OR banana OR cherry OR date").is_empty());
            if !clean(&db, 3, 1) {
                break;
            }
        }
        let rows: i64 = db
            .query_row("SELECT count(*) FROM message", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 2);
        db.execute_batch("INSERT INTO search(search) VALUES('integrity-check')")
            .unwrap();
    }
}

/// Random page, abandon, publish and partial cleanup steps against a plain model.
#[test]
fn random_histories_match_a_model() {
    let (mut changed, mut published, mut overlapping) = (0, 0, 0);
    for seed in 1..=150u64 {
        let tmp = tempfile::tempdir().unwrap();
        let db = open(&tmp.path().join("t.db"), false);
        db.execute_batch("PRAGMA synchronous=OFF").unwrap();
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut random = |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 20) % n
        };
        let mut shown = std::collections::BTreeMap::new();
        let mut scan = std::collections::BTreeMap::new();
        let (mut current, mut generation) = (0, 1);
        for _ in 0..60 {
            let id = format!("m{}", random(4));
            match random(12) {
                0..=6 => {
                    let body = format!("w{}", random(3));
                    put(&db, generation, &id, &body, true);
                    let previous = scan.insert(id, body.clone());
                    changed += u32::from(previous.is_some_and(|old| old != body));
                }
                7 => {
                    unstage(&db, &id, None);
                    scan.remove(&id);
                }
                8 => {
                    generation += 1;
                    scan.clear();
                }
                9 => {
                    db.execute("UPDATE scope SET visible=?", [generation])
                        .unwrap();
                    current = generation;
                    generation += 1;
                    shown = std::mem::take(&mut scan);
                    published += 1;
                }
                _ => {
                    clean(&db, current, 1);
                    overlapping += u32::from(!scan.is_empty());
                }
            }
            let rows: Vec<Mail> = db
                .prepare(
                    "SELECT remote_id,body FROM message m JOIN scope s ON s.id=m.scope
                     WHERE born<=visible AND seen>=visible ORDER BY remote_id,body",
                )
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            let model: Vec<Mail> = shown.iter().map(|(a, b)| (a.clone(), b.clone())).collect();
            assert_eq!(rows, model, "seed {seed}");
        }
        db.execute_batch("INSERT INTO search(search) VALUES('integrity-check')")
            .unwrap();
    }
    assert!(changed > 100 && published > 100 && overlapping > 100);
}

/// About 8 KiB. `uniform` matches the T12 and T13 text, otherwise common words repeat.
fn body(seed: u64, uniform: bool) -> String {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut text = String::with_capacity(8300);
    for w in 0..1400u64 {
        let word = if uniform {
            (w * 7919 + seed * 31) % 50_000
        } else {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let u = (state >> 11) as f64 / (1u64 << 53) as f64;
            (50_000.0 * u.powi(4)) as u64
        };
        text.push_str(&format!("w{word:x} "));
    }
    text.truncate(8192);
    text
}

fn timed(step: impl FnOnce()) -> Duration {
    let start = Instant::now();
    step();
    start.elapsed()
}

/// REPLACE_N messages (default 2000), REPLACE_TEXT=uniform|skewed. REPLACE_CLEANUP=1 runs only
/// full turnover with batched cleanup. During cleanup, REPLACE_AUTOCHECKPOINT sets
/// wal_autocheckpoint and REPLACE_AUTOMERGE sets FTS5 automerge (0 turns either off).
/// REPLACE_MEMSEC=1 turns on cipher_memory_security for the whole process.
#[test]
#[ignore = "measurement, run with --release --ignored --nocapture"]
fn measure() {
    let count: usize = std::env::var("REPLACE_N").map_or(2000, |n| n.parse().unwrap());
    let uniform = std::env::var("REPLACE_TEXT").is_ok_and(|t| t == "uniform");
    let probe = Connection::open_in_memory().unwrap();
    if std::env::var("REPLACE_MEMSEC").is_ok_and(|v| v == "1") {
        // Process-wide. SQLCipher 4.21 keeps it on once set, so off runs need their own process.
        probe
            .execute_batch("PRAGMA cipher_memory_security=ON")
            .unwrap();
    }
    let memsec: String = probe
        .query_row("PRAGMA cipher_memory_security", [], |r| r.get(0))
        .unwrap();
    println!("{count} messages, uniform={uniform}, cipher_memory_security={memsec}. Times in ms.");
    println!(
        "case|index|unchanged|delete|scan total|scan max|publish|clean total|clean p50|clean p95|clean max|max at batch|batches over 500|checkpoint|search before clean|search after|file MiB"
    );
    let old: Vec<_> = (0..count)
        .map(|i| (i.to_string(), body(i as u64, uniform)))
        .collect();
    let few: Vec<_> = (0..count)
        .map(|i| match i % 100 {
            0 => (i.to_string(), body((i + count) as u64, uniform)),
            _ => old[i].clone(),
        })
        .collect();
    let all: Vec<_> = (0..count)
        .map(|i| (format!("n{i}"), old[i].1.clone()))
        .collect();
    let indexes: &[bool] = match std::env::var_os("REPLACE_EXTERNAL_ONLY") {
        Some(_) => &[false],
        None => &[false, true],
    };
    let focus = std::env::var_os("REPLACE_CLEANUP").is_some();
    for (case, new) in [("1% changed", &few), ("all new IDs", &all)] {
        if focus && case != "all new IDs" {
            continue;
        }
        for &contentless in indexes {
            for (keep, batched) in [(false, false), (true, false), (false, true), (true, true)] {
                if focus && !batched {
                    continue;
                }
                let plan = Plan {
                    keep,
                    batched,
                    contentless,
                };
                run(case, plan, &old, new);
            }
        }
    }
}

fn run(case: &str, plan: Plan, old: &[Mail], new: &[Mail]) {
    let tmp =
        tempfile::tempdir_in(std::env::var_os("REPLACE_DIR").unwrap_or("/var/tmp".into())).unwrap();
    let path = tmp.path().join("t.db");
    let mut db = open(&path, plan.contentless);
    for page in old.chunks(PAGE) {
        stage(&mut db, 1, page, false);
    }
    publish(&mut db, 1, true);
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let scan: Vec<_> = new
        .chunks(PAGE)
        .map(|page| timed(|| stage(&mut db, 2, page, plan.keep)))
        .collect();
    let swap = timed(|| publish(&mut db, 2, plan.batched));
    let query = |db: &Connection| {
        let mut times: Vec<_> = (0..11)
            .map(|_| timed(|| assert!(!search(db, "w1 OR w2").is_empty())))
            .collect();
        times.sort();
        times[5]
    };
    let before = query(&db);
    let batch = std::env::var("REPLACE_BATCH").map_or(PAGE, |n| n.parse().unwrap());
    if let Ok(n) = std::env::var("REPLACE_AUTOCHECKPOINT") {
        let set: i64 = db
            .query_row(&format!("PRAGMA wal_autocheckpoint={n}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(set.to_string(), n);
    }
    if let Ok(n) = std::env::var("REPLACE_AUTOMERGE") {
        db.execute(
            "INSERT INTO search(search,rank) VALUES('automerge',?)",
            [n.parse::<i64>().unwrap()],
        )
        .unwrap();
    }
    let mut cleaning = Vec::new();
    let mut more = plan.batched;
    while more {
        cleaning.push(timed(|| more = clean(&db, 2, batch)));
    }
    // Deferred WAL work belongs to the cleanup, so time it separately.
    let checkpoint = timed(|| {
        db.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))
            .unwrap()
    });
    let after = query(&db);
    let expected: BTreeSet<_> = new.iter().cloned().collect();
    assert!(visible(&db) == expected, "wrong inventory");
    let max = |t: &[Duration]| t.iter().max().copied().unwrap_or_default();
    let mut sorted = cleaning.clone();
    sorted.sort();
    let pct = |q: f64| match sorted.len() {
        0 => Duration::ZERO,
        n => sorted[((n - 1) as f64 * q).round() as usize],
    };
    let slowest = cleaning.iter().enumerate().max_by_key(|(_, t)| **t);
    let over = cleaning.iter().filter(|t| t.as_millis() > 500).count();
    println!(
        "{case}|{}|{}|{}|{:.0}|{:.0}|{:.0}|{:.0}|{:.0}|{:.0}|{:.0}|{}/{}|{over}|{:.0}|{:.1}|{:.1}|{}",
        if plan.contentless {
            "contentless"
        } else {
            "external"
        },
        if plan.keep { "kept" } else { "reindexed" },
        if plan.batched {
            "batches"
        } else {
            "with publish"
        },
        ms(scan.iter().sum()),
        ms(max(&scan)),
        ms(swap),
        ms(cleaning.iter().sum()),
        ms(pct(0.5)),
        ms(pct(0.95)),
        ms(max(&cleaning)),
        slowest.map_or(0, |(i, _)| i + 1),
        cleaning.len(),
        ms(checkpoint),
        ms(before),
        ms(after),
        std::fs::metadata(&path).unwrap().len() >> 20
    );
}
