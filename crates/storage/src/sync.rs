use crate::{Error, Result, Store};
use aether_core::{Checkpoint, CheckpointError, Scope};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

/// Full scans publish only on Complete. Reset discards partial scans, never the visible view.
pub enum Page {
    Reset,
    More(String),
    Complete(String),
    Delta(String),
}

/// A scan reuses the stored row of an ID whose body is unchanged, so an ID must never
/// name a different message in a later protocol epoch. Include the epoch, such as an
/// IMAP UIDVALIDITY, in the ID.
pub enum Change<'a> {
    Put { id: &'a str, body: &'a str },
    Delete { id: &'a str },
}

#[derive(Debug, PartialEq, Eq)]
pub enum OperationState {
    Pending,
    Uncertain,
    Blocked,
}

pub struct Operation {
    pub id: [u8; 16],
    pub payload: Vec<u8>,
}

// Per-ID statements, bound as account, scope, ID, body, visible, generation. `+seen` keeps
// SQLite from choosing index `dead`, which scans the whole scope for each message (T14).
const DROP_FUTURE: &str = "DELETE FROM message WHERE account=?1 AND scope=?2 AND remote_id=?3
    AND body IS NOT ?4 AND born>?5";
const EXPIRE: &str = "UPDATE message SET seen=?5 WHERE account=?1 AND scope=?2 AND remote_id=?3
    AND body IS NOT ?4 AND +seen>?5";
const EXTEND: &str = "UPDATE message SET seen=?6 WHERE account=?1 AND scope=?2 AND remote_id=?3
    AND body=?4 AND +seen>=?5";
const INSERT: &str = "INSERT INTO message(account,scope,remote_id,body,born,seen)
    VALUES(?1,?2,?3,?4,?5,?5)";
const CLEAN: &str = "DELETE FROM message WHERE rowid IN (
    SELECT m.rowid FROM scope s JOIN message m
    ON m.account=s.account AND m.scope=s.id AND m.seen<s.visible LIMIT ?)";

/// Record an ID in the scan of generation `g` while `v` stays visible. `None` drops it
/// from the scan. Rows the scan leaves untouched expire when it is published.
fn stage(
    tx: &Transaction,
    key: [&[u8; 8]; 2],
    v: i64,
    g: i64,
    id: &str,
    body: Option<&str>,
) -> Result<()> {
    let [account, folder] = key;
    // Undo what this scan, or an abandoned one, recorded for the ID. A matching body is spared.
    tx.execute(DROP_FUTURE, params![account, folder, id, body, v])?;
    tx.execute(EXPIRE, params![account, folder, id, body, v])?;
    let Some(body) = body else { return Ok(()) };
    // Rows with seen < v are dead. Extending one would revive it before cleanup.
    if tx.execute(EXTEND, params![account, folder, id, body, v, g])? == 0 {
        tx.execute(INSERT, params![account, folder, id, body, g])?;
    }
    Ok(())
}

// Big-endian bytes preserve the core's full unsigned range in SQLite.
fn load(db: &Connection, scope: Scope) -> Result<Checkpoint> {
    let snapshot = db
        .query_row(
            "SELECT revision,cursor FROM scope WHERE account=? AND id=?",
            [scope.account.to_be_bytes(), scope.id.to_be_bytes()],
            |r| {
                Ok(Checkpoint::restore(
                    scope,
                    u64::from_be_bytes(r.get(0)?),
                    r.get(1)?,
                ))
            },
        )
        .optional()?;
    Ok(snapshot.unwrap_or_else(|| Checkpoint::new(scope)))
}

impl Store {
    pub fn checkpoint(&self, scope: Scope) -> Result<Checkpoint> {
        load(&self.db, scope)
    }

    /// A partial scan continuation is distinct from a committed provider cursor.
    pub fn continuation(&self, scope: Scope) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT resume FROM scope WHERE account=? AND id=?",
                [scope.account.to_be_bytes(), scope.id.to_be_bytes()],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// Commit page effects and progress together. Callers must reset before a new full scan.
    /// Publishing moves a pointer. Replaced rows stay until `clean` removes them.
    pub fn apply(
        &mut self,
        request: &Checkpoint,
        page: Page,
        changes: &[Change<'_>],
    ) -> Result<Checkpoint> {
        let scan = matches!(page, Page::More(_) | Page::Complete(_));
        let publish = matches!(page, Page::Complete(_));
        let reset = matches!(page, Page::Reset);
        let (cursor, resume) = match page {
            Page::Reset if changes.is_empty() => (None, None),
            Page::Delta(token) if request.cursor().is_some() => (Some(token), None),
            Page::More(token) if request.cursor().is_none() => (None, Some(token)),
            Page::Complete(token) if request.cursor().is_none() => (Some(token), None),
            _ => return Err(Error::InvalidInput),
        };
        let scope = request.scope();
        let account = scope.account.to_be_bytes();
        let folder = scope.id.to_be_bytes();
        let tx = self.db.transaction()?;
        let next = load(&tx, scope)?
            .advance(request, cursor)
            .map_err(Error::Checkpoint)?;
        let (visible, mut generation): (i64, i64) = tx
            .query_row(
                "SELECT visible,generation FROM scope WHERE account=? AND id=?",
                [account, folder],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .unwrap_or((0, 1));
        if reset {
            generation = generation
                .checked_add(1)
                .ok_or(Error::Checkpoint(CheckpointError::RevisionExhausted))?;
        }
        tx.execute(
            "INSERT INTO scope VALUES(?,?,?,?,?,?,?) ON CONFLICT(account,id)
            DO UPDATE SET revision=excluded.revision,cursor=excluded.cursor,resume=excluded.resume,
            visible=excluded.visible,generation=excluded.generation",
            params![
                account,
                folder,
                next.revision().to_be_bytes(),
                next.cursor(),
                resume,
                if publish { generation } else { visible },
                generation
            ],
        )?;
        if reset {
            tx.execute(
                "UPDATE intent SET state='blocked' WHERE account=? AND scope=? AND state='pending'",
                [account, folder],
            )?;
        }
        for change in changes {
            let (id, body) = match change {
                Change::Put { id, body } => (*id, Some(*body)),
                Change::Delete { id } => (*id, None),
            };
            if id.is_empty() {
                return Err(Error::InvalidInput);
            }
            if scan {
                stage(&tx, [&account, &folder], visible, generation, id, body)?;
                continue;
            }
            // A delta edits the visible inventory. No scan is active, so no future rows exist.
            tx.execute(
                "DELETE FROM message WHERE account=?1 AND scope=?2 AND remote_id=?3
                AND born<=?4 AND +seen>=?4",
                params![account, folder, id, visible],
            )?;
            if let Some(body) = body {
                tx.execute(INSERT, params![account, folder, id, body, visible])?;
            }
        }
        tx.commit()?;
        Ok(next)
    }

    /// Delete up to `limit` rows that no reader can see again, and up to 1 MiB of a finished
    /// outgoing message, in short transactions. Returns true if more may remain. Call it
    /// between foreground work, and after unlock, because a crash or lock can leave rows
    /// behind.
    // shortcut: rows of an abandoned scan wait for the next publication. Add a sweep if
    // repeated resets without completion ever grow a profile.
    pub fn clean(&mut self, limit: usize) -> Result<bool> {
        let bound = i64::try_from(limit).map_err(|_| Error::InvalidInput)?;
        if bound == 0 {
            return Err(Error::InvalidInput);
        }
        let purged = crate::outbox::purge(&self.db)?;
        Ok(self.db.execute(CLEAN, [bound])? == limit || purged)
    }

    /// Return up to 100 scoped remote IDs matching an FTS5 expression.
    pub fn search(&self, scope: Scope, query: &str) -> Result<Vec<String>> {
        let mut stmt = self.db.prepare(
            "SELECT remote_id FROM search JOIN message m ON m.rowid=search.rowid
            JOIN scope s ON s.account=m.account AND s.id=m.scope
            WHERE search MATCH ? AND m.account=? AND m.scope=?
            AND m.born<=s.visible AND m.seen>=s.visible ORDER BY m.rowid LIMIT 100",
        )?;
        Ok(stmt
            .query_map(
                params![query, scope.account.to_be_bytes(), scope.id.to_be_bytes()],
                |r| r.get(0),
            )?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn rebuild_search(&mut self) -> Result<()> {
        self.db
            .execute("INSERT INTO search(search) VALUES('rebuild')", [])?;
        Ok(())
    }

    /// Idempotency IDs are unique per account, including completed work.
    pub fn enqueue(&mut self, base: &Checkpoint, op: &Operation) -> Result<()> {
        let scope = base.scope();
        if op.payload.is_empty() {
            return Err(Error::InvalidInput);
        }
        let tx = self.db.transaction()?;
        let account = scope.account.to_be_bytes();
        let folder = scope.id.to_be_bytes();
        let state = if base.cursor().is_some() && load(&tx, scope)? == *base {
            "pending"
        } else {
            "blocked"
        };
        let inserted = tx.execute(
            "INSERT INTO intent(account,scope,id,payload,state) VALUES(?,?,?,?,?)
            ON CONFLICT(account,id) DO NOTHING",
            params![account, folder, op.id, op.payload, state],
        )?;
        if inserted == 0
            && !tx.query_row(
                "SELECT scope=? AND payload=? FROM intent WHERE account=? AND id=?",
                params![folder, op.payload, account, op.id],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err(Error::Conflict);
        }
        tx.commit()?;
        Ok(())
    }

    /// Persist uncertainty before handing work to the network. An unresolved
    /// head blocks later actions in this scope, never an unrelated account.
    pub fn claim(&mut self, scope: Scope) -> Result<Option<Operation>> {
        let tx = self.db.transaction()?;
        let op = tx
            .query_row(
                "UPDATE intent SET state='uncertain'
             WHERE state='pending' AND seq=(
                SELECT seq FROM intent WHERE account=? AND scope=? AND state!='done'
                ORDER BY seq LIMIT 1
             ) RETURNING id,payload",
                [scope.account.to_be_bytes(), scope.id.to_be_bytes()],
                |r| {
                    Ok(Operation {
                        id: r.get(0)?,
                        payload: r.get(1)?,
                    })
                },
            )
            .optional()?;
        tx.commit()?;
        Ok(op)
    }

    /// Inspect the oldest unfinished item after restart without dispatching it.
    pub fn outstanding(&self, scope: Scope) -> Result<Option<(Operation, OperationState)>> {
        let head = self
            .db
            .query_row(
                "SELECT id,payload,state FROM intent
             WHERE account=? AND scope=? AND state!='done' ORDER BY seq LIMIT 1",
                [scope.account.to_be_bytes(), scope.id.to_be_bytes()],
                |r| {
                    let state = match r.get::<_, String>(2)?.as_str() {
                        "pending" => OperationState::Pending,
                        "uncertain" => OperationState::Uncertain,
                        "blocked" => OperationState::Blocked,
                        _ => return Err(rusqlite::Error::InvalidQuery),
                    };
                    Ok((
                        Operation {
                            id: r.get(0)?,
                            payload: r.get(1)?,
                        },
                        state,
                    ))
                },
            )
            .optional()?;
        Ok(head)
    }

    /// Resolve only after confirming the remote effect or explicit user resolution.
    pub fn resolve(&mut self, scope: Scope, id: [u8; 16]) -> Result<()> {
        let updated = self.db.execute(
            "UPDATE intent SET state='done' WHERE account=? AND scope=? AND id=?
             AND state IN ('uncertain','blocked','done')",
            params![scope.account.to_be_bytes(), scope.id.to_be_bytes(), id],
        )?;
        if updated == 0 {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::BTreeMap,
        iter, thread,
        time::{Duration, Instant},
    };

    type Model = BTreeMap<String, String>;
    type Edits = [(String, Option<String>)];

    fn open() -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let pass = "synthetic test passphrase";
        Store::create(&dir, pass).unwrap();
        let store = Store::unlock(&dir, pass).unwrap();
        (tmp, store)
    }

    fn plan(store: &Store, sql: &str) -> String {
        let mut stmt = store
            .db
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        let nulls = iter::repeat_n(rusqlite::types::Null, stmt.parameter_count());
        let rows = stmt
            .query_map(rusqlite::params_from_iter(nulls), |r| r.get::<_, String>(3))
            .unwrap();
        rows.map(|row| row.unwrap()).collect::<Vec<_>>().join("; ")
    }

    #[test]
    fn statements_use_the_intended_indexes() {
        let (_tmp, store) = open();
        for sql in [DROP_FUTURE, EXPIRE, EXTEND] {
            let plan = plan(&store, sql);
            let unique = plan.contains("sqlite_autoindex_message_1");
            assert!(unique && !plan.contains("INDEX dead"), "{plan}");
        }
        let plan = plan(&store, CLEAN);
        assert!(plan.contains("INDEX dead"), "{plan}");
    }

    fn edit(model: &mut Model, page: &Edits) {
        for (id, body) in page {
            match body {
                Some(body) => model.insert(id.clone(), body.clone()),
                None => model.remove(id),
            };
        }
    }

    fn visible(store: &Store, scope: Scope) -> Vec<(String, String)> {
        let key = [scope.account.to_be_bytes(), scope.id.to_be_bytes()];
        store
            .db
            .prepare(
                "SELECT remote_id,body FROM message m JOIN scope s ON s.account=m.account
                AND s.id=m.scope WHERE m.account=? AND m.scope=?
                AND born<=visible AND seen>=visible ORDER BY remote_id",
            )
            .unwrap()
            .query_map(key, |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|row| row.unwrap())
            .collect()
    }

    /// Random scans, abandoned scans, deltas and cleanup against a plain model of what
    /// readers see. Scopes in several accounts share remote IDs.
    #[test]
    fn random_histories_match_a_model() {
        let (_tmp, mut store) = open();
        store.db.execute_batch("PRAGMA synchronous=OFF").unwrap();
        let (mut published, mut abandoned, mut deltas, mut overlapping) = (0, 0, 0, 0);
        for seed in 1..=100u64 {
            let scope = Scope {
                account: seed % 3,
                id: seed,
            };
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut random = |n: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 20) % n
            };
            let (mut shown, mut scan, mut synced) = (Model::new(), Model::new(), false);
            for step in 0..60 {
                let page: Vec<_> = (0..1 + random(3))
                    .map(|_| {
                        let id = format!("m{}", random(5));
                        (id, (random(4) > 0).then(|| format!("w{}", random(3))))
                    })
                    .collect();
                let changes: Vec<_> = page
                    .iter()
                    .map(|(id, body)| match body {
                        Some(body) => Change::Put { id, body },
                        None => Change::Delete { id },
                    })
                    .collect();
                let base = store.checkpoint(scope).unwrap();
                let token = format!("t{step}");
                match (random(10), synced) {
                    (0..=5, true) => {
                        store.apply(&base, Page::Delta(token), &changes).unwrap();
                        edit(&mut shown, &page);
                        deltas += 1;
                    }
                    (0..=5, false) => {
                        store.apply(&base, Page::More(token), &changes).unwrap();
                        edit(&mut scan, &page);
                    }
                    (6 | 7, false) => {
                        store.apply(&base, Page::Complete(token), &changes).unwrap();
                        edit(&mut scan, &page);
                        shown = std::mem::take(&mut scan);
                        synced = true;
                        published += 1;
                    }
                    (6..=8, _) => {
                        store.apply(&base, Page::Reset, &[]).unwrap();
                        abandoned += u32::from(!scan.is_empty());
                        scan.clear();
                        synced = false;
                    }
                    _ => {
                        store.clean(1).unwrap();
                        overlapping += u32::from(!synced);
                    }
                }
                let model: Vec<_> = shown.clone().into_iter().collect();
                assert_eq!(visible(&store, scope), model, "seed {seed} step {step}");
                let mut found = store.search(scope, "w1").unwrap();
                found.sort();
                let expected: Vec<_> = shown
                    .iter()
                    .filter(|(_, b)| *b == "w1")
                    .map(|(id, _)| id.clone())
                    .collect();
                assert_eq!(found, expected, "seed {seed} step {step}");
            }
            if !synced {
                let base = store.checkpoint(scope).unwrap();
                store
                    .apply(&base, Page::Complete("end".into()), &[])
                    .unwrap();
                shown = scan;
            }
            while store.clean(50).unwrap() {}
            let model: Vec<_> = shown.into_iter().collect();
            let rows: i64 = store
                .db
                .query_row(
                    "SELECT count(*) FROM message WHERE account=? AND scope=?",
                    [scope.account.to_be_bytes(), scope.id.to_be_bytes()],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(
                (visible(&store, scope), rows),
                (model.clone(), model.len() as i64)
            );
        }
        store
            .db
            .execute_batch("INSERT INTO search(search) VALUES('integrity-check')")
            .unwrap();
        println!(
            "published {published}, abandoned {abandoned}, deltas {deltas}, cleaned while scanning {overlapping}"
        );
        assert!(published > 100 && abandoned > 50 && deltas > 300 && overlapping > 100);
    }

    /// T16 left open whether the lock interrupt stops an FTS5 merge. `optimize` is one large
    /// merge of every segment.
    #[test]
    fn interrupt_stops_an_fts_merge() {
        let (_tmp, mut store) = open();
        let scope = Scope { account: 1, id: 1 };
        let items: Vec<_> = (0..1000u64)
            .map(|i| {
                let words = (0..1200u64).map(|w| format!("w{:x} ", (w * 7919 + i * 31) % 50_000));
                (i.to_string(), words.collect::<String>())
            })
            .collect();
        for (n, page) in items.chunks(125).enumerate() {
            let changes: Vec<_> = page
                .iter()
                .map(|(id, body)| Change::Put { id, body })
                .collect();
            let base = store.checkpoint(scope).unwrap();
            store
                .apply(&base, Page::More(n.to_string()), &changes)
                .unwrap();
        }
        let optimize = |store: &Store| {
            let start = Instant::now();
            let result = store
                .db
                .execute("INSERT INTO search(search) VALUES('optimize')", []);
            (result.map(|_| ()), start.elapsed())
        };
        let interrupter = store.interrupter();
        let stop = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            interrupter.interrupt();
        });
        let (merged, stopped) = optimize(&store);
        stop.join().unwrap();
        let code = merged.err().and_then(|e| e.sqlite_error_code());
        assert_eq!(
            code,
            Some(rusqlite::ErrorCode::OperationInterrupted),
            "{stopped:?}"
        );
        store
            .db
            .execute_batch("INSERT INTO search(search) VALUES('integrity-check')")
            .unwrap();
        let (merged, full) = optimize(&store);
        merged.unwrap();
        println!("merge interrupted after {stopped:?}, uninterrupted {full:?}");
        assert!(
            stopped < Duration::from_millis(500) && full > stopped * 2,
            "{stopped:?} {full:?}"
        );
    }
}
