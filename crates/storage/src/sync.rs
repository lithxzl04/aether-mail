use crate::{Error, Result, Store};
use aether_core::{Checkpoint, Scope};
use rusqlite::{Connection, OptionalExtension, params};

/// Full scans publish only on Complete. Reset discards partial scans, never the visible view.
pub enum Page {
    Reset,
    More(String),
    Complete(String),
    Delta(String),
}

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
    pub fn apply(
        &mut self,
        request: &Checkpoint,
        page: Page,
        changes: &[Change<'_>],
    ) -> Result<Checkpoint> {
        let staged = matches!(page, Page::More(_) | Page::Complete(_));
        let publish = matches!(page, Page::Complete(_));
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
        tx.execute(
            "INSERT INTO scope VALUES(?,?,?,?,?) ON CONFLICT(account,id)
            DO UPDATE SET revision=excluded.revision,cursor=excluded.cursor,resume=excluded.resume",
            params![
                account,
                folder,
                next.revision().to_be_bytes(),
                next.cursor(),
                resume
            ],
        )?;
        if next.cursor().is_none() && resume.is_none() {
            tx.execute(
                "UPDATE intent SET state='blocked' WHERE account=? AND scope=? AND state='pending'",
                [account, folder],
            )?;
            tx.execute(
                "DELETE FROM message WHERE account=? AND scope=? AND staged=1",
                [account, folder],
            )?;
        }
        for change in changes {
            let id = match change {
                Change::Put { id, .. } | Change::Delete { id } => *id,
            };
            if id.is_empty() {
                return Err(Error::InvalidInput);
            }
            tx.execute(
                "DELETE FROM message WHERE account=? AND scope=? AND remote_id=? AND staged=?",
                params![account, folder, id, staged],
            )?;
            if let Change::Put { body, .. } = change {
                tx.execute(
                    "INSERT INTO message(account,scope,remote_id,body,staged) VALUES(?,?,?,?,?)",
                    params![account, folder, id, body, staged],
                )?;
            }
        }
        if publish {
            tx.execute(
                "DELETE FROM message WHERE account=? AND scope=? AND staged=0",
                [account, folder],
            )?;
            tx.execute(
                "UPDATE message SET staged=0 WHERE account=? AND scope=? AND staged=1",
                [account, folder],
            )?;
        }
        tx.commit()?;
        Ok(next)
    }

    /// Return up to 100 scoped remote IDs matching an FTS5 expression.
    pub fn search(&self, scope: Scope, query: &str) -> Result<Vec<String>> {
        let mut stmt = self.db.prepare(
            "SELECT remote_id FROM search JOIN message m ON m.rowid=search.rowid
            WHERE search MATCH ? AND m.account=? AND m.scope=? AND m.staged=0 ORDER BY m.rowid LIMIT 100",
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
