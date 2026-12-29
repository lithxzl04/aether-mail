use crate::{Error, Result, Store};
use aether_core::{Checkpoint, CheckpointError, Scope};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::{collections::BTreeSet, time::Duration};

/// Full scans publish only on Complete. Reset discards partial scans, never the visible view.
pub enum Page {
    Reset,
    More(String),
    Complete(String),
    Delta(String),
}

/// What a server can change about a message without changing its text. Names are compared byte
/// for byte and cannot contain spaces, so an adapter must settle on one spelling of each.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub flags: BTreeSet<String>,
    /// Empty where the scope itself is the mailbox, as in IMAP.
    pub mailboxes: BTreeSet<String>,
}

/// What a list shows of a message. Like the text, it never changes under the same ID.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Envelope {
    pub sender: String,
    pub subject: String,
    /// When the server received it, in seconds since 1970.
    pub received: i64,
}

/// A mailbox inside a scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The name that [`Marks::mailboxes`] uses, or empty where the scope itself is the mailbox.
    pub remote: String,
    pub name: String,
    /// What it is for, as in RFC 8621, such as `inbox` or `trash`.
    pub role: Option<String>,
}

/// A scan reuses the stored row of an ID whose content is unchanged, so an ID must never
/// name a different message in a later protocol epoch. Include the epoch, such as an
/// IMAP UIDVALIDITY, in the ID.
pub enum Change<'a> {
    Put {
        id: &'a str,
        body: &'a str,
        envelope: &'a Envelope,
        marks: &'a Marks,
    },
    /// Replaces the marks of a stored message and keeps its text. Only in a Delta. Conflict if
    /// the message is not stored, because then the cursor promised more than was returned.
    Mark {
        id: &'a str,
        marks: &'a Marks,
    },
    Delete {
        id: &'a str,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum OperationState {
    Pending,
    /// Pending, but not to be sent before this time since 1970.
    Held(Duration),
    /// The effect is unknown. `reads` counts the checks spent on it, and the next one may go
    /// out after `wait`, counted from when it was saved or loaded, whichever is later.
    Uncertain {
        reads: u32,
        wait: Duration,
    },
    Blocked,
}

/// Why a change is not tried any more. It certainly did not happen, except for `Unconfirmed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The server's state had moved on.
    Conflict,
    Forbidden,
    /// The message no longer exists.
    Gone,
    Invalid,
    /// The server, or this version of Aether, cannot do it.
    Unsupported,
    /// It was sent, and the server did not show it in any check.
    Unconfirmed,
}

const REFUSALS: [(Refusal, &str); 6] = [
    (Refusal::Conflict, "conflict"),
    (Refusal::Forbidden, "forbidden"),
    (Refusal::Gone, "gone"),
    (Refusal::Invalid, "invalid"),
    (Refusal::Unsupported, "unsupported"),
    (Refusal::Unconfirmed, "unconfirmed"),
];

pub struct Operation {
    pub id: [u8; 16],
    pub payload: Vec<u8>,
}

// A NULL in any of these matches no row.
macro_rules! same_text {
    () => {
        "received IS ?9 AND sender IS ?10 AND subject IS ?11 AND EXISTS(
            SELECT 1 FROM message_text WHERE message=local_id AND body=?4)"
    };
}
macro_rules! same {
    () => {
        concat!("(flags IS ?5 AND mailboxes IS ?6 AND ", same_text!(), ")")
    };
}
// Per-ID statements, bound as account, scope, ID, body, flags, mailboxes, visible, generation,
// received, sender, subject.
// `+seen` keeps SQLite from choosing index `dead`, which scans the whole scope for each
// message (T14).
const DROP_FUTURE: &str = concat!(
    "DELETE FROM message WHERE account=?1 AND scope=?2 AND remote_id=?3 AND born>?7 AND NOT ",
    same!()
);
const EXPIRE: &str = concat!(
    "UPDATE message SET seen=?7 WHERE account=?1 AND scope=?2 AND remote_id=?3 AND +seen>?7
    AND NOT ",
    same!()
);
const EXTEND: &str = concat!(
    "UPDATE message SET seen=?8 WHERE account=?1 AND scope=?2 AND remote_id=?3 AND +seen>=?7
    AND ",
    same!()
);
const REMARK: &str = concat!(
    "UPDATE message SET flags=?5,mailboxes=?6 WHERE account=?1 AND scope=?2 AND remote_id=?3
    AND born<=?7 AND +seen>=?7 AND ",
    same_text!()
);
const MARK: &str = "UPDATE message SET flags=?5,mailboxes=?6 WHERE account=?1 AND scope=?2
    AND remote_id=?3 AND born<=?4 AND +seen>=?4";
const STORED: &str = "SELECT m.remote_id,m.flags,m.mailboxes FROM scope s JOIN message m
    ON m.account=s.account AND m.scope=s.id
    WHERE s.account=? AND s.id=? AND m.remote_id>?
    AND m.born<=s.visible AND +m.seen>=s.visible ORDER BY m.remote_id LIMIT ?";
const CLEAN: &str = "DELETE FROM message WHERE rowid IN (
    SELECT m.rowid FROM scope s JOIN message m
    ON m.account=s.account AND m.scope=s.id AND m.seen<s.visible LIMIT ?)";

/// One spelling for each set, so equal marks are equal text.
fn joined(names: &BTreeSet<String>) -> Result<String> {
    let bad = |c: char| c.is_whitespace() || c.is_control();
    if names
        .iter()
        .any(|name| name.is_empty() || name.contains(bad))
    {
        return Err(Error::InvalidInput);
    }
    Ok(names
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" "))
}

pub(crate) fn split(names: String) -> BTreeSet<String> {
    names.split_whitespace().map(str::to_owned).collect()
}

/// Text, envelope, flags and mailboxes as stored.
type Content<'a> = (&'a str, &'a Envelope, String, String);

fn insert(
    tx: &Transaction,
    [account, folder]: [&[u8; 8]; 2],
    generation: i64,
    id: &str,
    (body, envelope, flags, mailboxes): &Content,
) -> Result<()> {
    let Envelope {
        sender,
        subject,
        received,
    } = envelope;
    tx.execute(
        "INSERT INTO message(account,scope,remote_id,flags,mailboxes,born,seen,
            received,sender,subject,fetched) VALUES(?1,?2,?3,?4,?5,?6,?6,?7,?8,?9,
            EXISTS(SELECT 1 FROM content WHERE account=?1 AND scope=?2 AND remote_id=?3))",
        params![
            account, folder, id, flags, mailboxes, generation, received, sender, subject
        ],
    )?;
    tx.execute(
        "INSERT INTO message_text VALUES(last_insert_rowid(),?)",
        [body],
    )?;
    Ok(())
}

/// Record an ID in the scan of generation `g` while `v` stays visible. `None` drops it
/// from the scan. Rows the scan leaves untouched expire when it is published.
// shortcut: a message whose marks changed since the last scan gets a new row, text and index
// entries included. Version the marks on their own if rescans prove slow.
fn stage(
    tx: &Transaction,
    key: [&[u8; 8]; 2],
    v: i64,
    g: i64,
    id: &str,
    content: Option<&Content>,
) -> Result<()> {
    let [account, folder] = key;
    let (body, envelope, flags, mailboxes) = match content {
        Some((body, envelope, flags, mailboxes)) => {
            (Some(body), Some(envelope), Some(flags), Some(mailboxes))
        }
        None => (None, None, None, None),
    };
    // Rows with seen < v are dead. Extending one would revive it before cleanup.
    let row = params![
        account,
        folder,
        id,
        body,
        flags,
        mailboxes,
        v,
        g,
        envelope.map(|e| e.received),
        envelope.map(|e| &e.sender),
        envelope.map(|e| &e.subject)
    ];
    // Undo what this scan, or an abandoned one, recorded for the ID. Matching content is spared.
    for sql in [DROP_FUTURE, EXPIRE] {
        tx.execute(sql, row)?;
    }
    let Some(content) = content else {
        return Ok(());
    };
    if tx.execute(EXTEND, row)? == 0 {
        insert(tx, key, g, id, content)?;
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

/// Rounded up, so a wait is never shortened. One too long to store becomes the longest.
pub(crate) fn millis(wait: Duration) -> i64 {
    i64::try_from(wait.as_nanos().div_ceil(1_000_000)).unwrap_or(i64::MAX)
}

impl Store {
    /// The scope of a remote folder, created on first use. `remote` is whatever the adapter
    /// needs to find the folder again. A scope is only deleted with its account, so its id is
    /// never reused.
    pub fn bind(&mut self, account: u64, remote: &str) -> Result<Scope> {
        if remote.is_empty() {
            return Err(Error::InvalidInput);
        }
        let key = account.to_be_bytes();
        let tx = self.db.transaction()?;
        let bound = tx
            .query_row(
                "SELECT id FROM scope WHERE account=? AND remote=?",
                params![key, remote],
                |r| r.get(0),
            )
            .optional()?;
        let id = match bound {
            Some(id) => u64::from_be_bytes(id),
            None => {
                let last: Option<[u8; 8]> =
                    tx.query_row("SELECT max(id) FROM scope WHERE account=?", [key], |r| {
                        r.get(0)
                    })?;
                let id = last
                    .map_or(0, u64::from_be_bytes)
                    .checked_add(1)
                    .ok_or(Error::Conflict)?;
                tx.execute(
                    "INSERT INTO scope(account,id,revision,visible,generation,remote)
                    VALUES(?,?,?,0,1,?)",
                    params![key, id.to_be_bytes(), 0u64.to_be_bytes(), remote],
                )?;
                id
            }
        };
        tx.commit()?;
        Ok(Scope { account, id })
    }

    /// Every scope bound to a remote folder, oldest first.
    pub fn bound(&self, account: u64) -> Result<Vec<(Scope, String)>> {
        let mut stmt = self.db.prepare(
            "SELECT id,remote FROM scope WHERE account=? AND remote IS NOT NULL ORDER BY id",
        )?;
        let scopes = stmt.query_map([account.to_be_bytes()], |r| {
            let id = u64::from_be_bytes(r.get(0)?);
            Ok((Scope { account, id }, r.get(1)?))
        })?;
        Ok(scopes.collect::<rusqlite::Result<_>>()?)
    }

    /// Names the mailboxes of a bound scope and says what they are for. Others stay as they are.
    pub fn describe(&mut self, scope: Scope, places: &[Place]) -> Result<()> {
        let (account, folder) = (scope.account.to_be_bytes(), scope.id.to_be_bytes());
        let tx = self.db.transaction()?;
        for Place { remote, name, role } in places {
            if remote.contains(|c: char| c.is_whitespace() || c.is_control()) {
                return Err(Error::InvalidInput);
            }
            // Every round describes them again, so an unchanged one must not be written.
            tx.execute(
                "INSERT INTO mailbox(account,scope,remote,name,role) VALUES(?,?,?,?,?)
                ON CONFLICT(account,scope,remote) DO UPDATE
                SET name=excluded.name,role=excluded.role
                WHERE name!=excluded.name OR role IS NOT excluded.role",
                params![account, folder, remote, name, role],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Takes the role from the mailboxes of a scope that the server does not list any more. Or it
    /// would not be clear where a move goes once another one has that role. Their mail stays. Spam
    /// stays spam, because the pictures in it must not be loaded.
    pub fn retire(&mut self, scope: Scope, listed: &[Place]) -> Result<()> {
        let key = [scope.account.to_be_bytes(), scope.id.to_be_bytes()];
        let tx = self.db.transaction()?;
        let known = tx
            .prepare("SELECT id,remote FROM mailbox WHERE account=? AND scope=? AND role!='junk'")?
            .query_map(key, |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<(i64, String)>>>()?;
        for (id, remote) in known {
            if !listed.iter().any(|place| place.remote == remote) {
                tx.execute("UPDATE mailbox SET role=NULL WHERE id=?", [id])?;
            }
        }
        Ok(tx.commit()?)
    }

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
            "INSERT INTO scope(account,id,revision,cursor,resume,visible,generation)
            VALUES(?,?,?,?,?,?,?) ON CONFLICT(account,id)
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
        let mut places = BTreeSet::new();
        for change in changes {
            let (id, text, marks) = match change {
                Change::Put {
                    id,
                    body,
                    envelope,
                    marks,
                } => (*id, Some((*body, *envelope)), Some(*marks)),
                Change::Mark { id, marks } if !scan => (*id, None, Some(*marks)),
                Change::Mark { .. } => return Err(Error::InvalidInput),
                Change::Delete { id } => (*id, None, None),
            };
            if id.is_empty() {
                return Err(Error::InvalidInput);
            }
            let marks = marks
                .map(|m| Ok::<_, Error>((joined(&m.flags)?, joined(&m.mailboxes)?)))
                .transpose()?;
            let key = [&account, &folder];
            // `placed` can only refer to a mailbox that has a row. The adapter names it later.
            let names = marks.iter().flat_map(|(_, names)| names.split(' '));
            for name in names {
                if !places.contains(name) {
                    tx.execute(
                        "INSERT INTO mailbox(account,scope,remote,name) VALUES(?1,?2,?3,?3)
                        ON CONFLICT DO NOTHING",
                        params![account, folder, name],
                    )?;
                    places.insert(name.to_owned());
                }
            }
            // A delta edits the visible inventory. No scan is active, so no future rows exist.
            if let (None, Some((flags, mailboxes))) = (text, &marks) {
                let row = params![account, folder, id, visible, flags, mailboxes];
                if tx.execute(MARK, row)? == 0 {
                    return Err(Error::Conflict);
                }
                continue;
            }
            let content = text
                .zip(marks)
                .map(|((body, envelope), (flags, mailboxes))| (body, envelope, flags, mailboxes));
            if scan {
                stage(&tx, key, visible, generation, id, content.as_ref())?;
                continue;
            }
            // A message that is sent again keeps its row, and with it the text fetched for it.
            if let Some((body, envelope, flags, mailboxes)) = &content {
                let row = params![
                    account,
                    folder,
                    id,
                    body,
                    flags,
                    mailboxes,
                    visible,
                    generation,
                    envelope.received,
                    envelope.sender,
                    envelope.subject
                ];
                if tx.execute(REMARK, row)? > 0 {
                    continue;
                }
            }
            tx.execute(
                "DELETE FROM message WHERE account=?1 AND scope=?2 AND remote_id=?3
                AND born<=?4 AND +seen>=?4",
                params![account, folder, id, visible],
            )?;
            if let Some(content) = &content {
                insert(&tx, key, visible, id, content)?;
            }
        }
        if publish {
            crate::flag::resume(&tx, scope)?;
        }
        tx.commit()?;
        Ok(next)
    }

    /// Delete up to `limit` rows that no reader can see again, as many old HTML versions, and up
    /// to 1 MiB each of a finished outgoing message and of its draft, in short transactions. Returns
    /// true if more may remain. Call it between foreground work, and after unlock, because a crash or lock can leave rows
    /// behind.
    // shortcut: rows of an abandoned scan wait for the next publication. Add a sweep if
    // repeated resets without completion ever grow a profile.
    pub fn clean(&mut self, limit: usize) -> Result<bool> {
        let bound = i64::try_from(limit).map_err(|_| Error::InvalidInput)?;
        if bound == 0 {
            return Err(Error::InvalidInput);
        }
        let purged = crate::outbox::purge(&self.db)? | crate::draft::purge(&self.db)?;
        let expired = self.db.execute(crate::content::EXPIRED, [bound])? == limit;
        Ok(self.db.execute(CLEAN, [bound])? == limit || expired || purged)
    }

    /// Up to `limit` visible messages after `after`, by the bytes of their IDs.
    pub fn stored(&self, scope: Scope, after: &str, limit: usize) -> Result<Vec<(String, Marks)>> {
        let limit = i64::try_from(limit).map_err(|_| Error::InvalidInput)?;
        let mut stmt = self.db.prepare(STORED)?;
        let (account, folder) = (scope.account.to_be_bytes(), scope.id.to_be_bytes());
        let rows = stmt.query_map(params![account, folder, after, limit], |r| {
            Ok((
                r.get(0)?,
                Marks {
                    flags: split(r.get(1)?),
                    mailboxes: split(r.get(2)?),
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The marks of a visible message, or `None` if there is no such message.
    pub fn marks(&self, scope: Scope, id: &str) -> Result<Option<Marks>> {
        Ok(self
            .db
            .query_row(
                "SELECT flags,mailboxes FROM message m JOIN scope s
                ON s.account=m.account AND s.id=m.scope
                WHERE m.account=? AND m.scope=? AND m.remote_id=?
                AND m.born<=s.visible AND +m.seen>=s.visible",
                params![scope.account.to_be_bytes(), scope.id.to_be_bytes(), id],
                |r| {
                    Ok(Marks {
                        flags: split(r.get(0)?),
                        mailboxes: split(r.get(1)?),
                    })
                },
            )
            .optional()?)
    }

    /// Return up to 100 scoped remote IDs matching an FTS5 expression.
    pub fn search(&self, scope: Scope, query: &str) -> Result<Vec<String>> {
        let mut stmt = self.db.prepare(
            "WITH found(id) AS (SELECT rowid FROM search WHERE search MATCH ?1
                UNION SELECT m.local_id FROM search_text JOIN content c ON c.id=search_text.rowid
                JOIN message m ON m.account=c.account AND m.scope=c.scope
                AND m.remote_id=c.remote_id WHERE search_text MATCH ?1)
            SELECT remote_id FROM found JOIN message m ON m.local_id=found.id
            JOIN scope s ON s.account=m.account AND s.id=m.scope
            WHERE m.account=?2 AND m.scope=?3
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
        Ok(self.db.execute_batch(
            "INSERT INTO search(search) VALUES('rebuild');
            INSERT INTO search_text(search_text) VALUES('rebuild');",
        )?)
    }

    /// Idempotency IDs are unique per account, among the changes that are not over.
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
            "INSERT INTO intent(account,scope,id,payload,state,generation)
            VALUES(?1,?2,?3,?4,?5,
                coalesce((SELECT generation FROM scope WHERE account=?1 AND id=?2),0))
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

    /// Persist uncertainty before handing work to the network. A pending, uncertain or blocked
    /// head blocks later actions in this scope, never an unrelated account.
    pub fn claim(&mut self, scope: Scope) -> Result<Option<Operation>> {
        let tx = self.db.transaction()?;
        let op = tx
            .query_row(
                "UPDATE intent SET state='uncertain',reads=0,wait=0
             WHERE state='pending' AND seq=(
                SELECT seq FROM intent WHERE account=? AND scope=? AND state NOT IN ('done','refused')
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
                "SELECT id,payload,state,reads,wait FROM intent
             WHERE account=? AND scope=? AND state NOT IN ('done','refused') ORDER BY seq LIMIT 1",
                [scope.account.to_be_bytes(), scope.id.to_be_bytes()],
                |r| {
                    let wait = Duration::from_millis(r.get::<_, i64>(4)? as u64);
                    let state = match r.get::<_, String>(2)?.as_str() {
                        "pending" if wait.is_zero() => OperationState::Pending,
                        "pending" => OperationState::Held(wait),
                        "uncertain" => OperationState::Uncertain {
                            reads: r.get(3)?,
                            wait,
                        },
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

    /// Undo a claim. Only for a write that certainly never left this process. After a reset the
    /// intent is blocked, like those that were waiting then. Conflict once it has been checked,
    /// because only a write that may have left is checked.
    pub fn release(&mut self, scope: Scope, id: [u8; 16]) -> Result<()> {
        let updated = self.db.execute(
            "UPDATE intent SET state=iif(generation=(SELECT generation FROM scope s
                WHERE s.account=intent.account AND s.id=intent.scope),'pending','blocked')
            WHERE account=? AND scope=? AND id=? AND state='uncertain' AND reads=0",
            params![scope.account.to_be_bytes(), scope.id.to_be_bytes(), id],
        )?;
        if updated == 0 {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    /// Save the progress of checking an uncertain intent. Count a read before sending it, so
    /// that a lock or crash cannot refund it, and save the wait again after its outcome.
    /// Conflict if the intent is not uncertain or `reads` would go down.
    pub fn save_check(
        &mut self,
        scope: Scope,
        id: [u8; 16],
        reads: u32,
        wait: Duration,
    ) -> Result<()> {
        let (account, folder) = (scope.account.to_be_bytes(), scope.id.to_be_bytes());
        let updated = self.db.execute(
            "UPDATE intent SET reads=?4,wait=?5 WHERE account=?1 AND scope=?2 AND id=?3
            AND state='uncertain' AND reads<=?4",
            params![account, folder, id, reads, millis(wait)],
        )?;
        if updated == 0 {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    /// Give up a claimed intent. It no longer holds up the queue, and stays listed until it is
    /// dismissed.
    pub fn refuse(&mut self, scope: Scope, id: [u8; 16], refusal: Refusal) -> Result<()> {
        let why = REFUSALS.iter().find(|(known, _)| *known == refusal);
        let (account, folder) = (scope.account.to_be_bytes(), scope.id.to_be_bytes());
        let updated = self.db.execute(
            "UPDATE intent SET state='refused',refusal=? WHERE account=? AND scope=? AND id=?
            AND state='uncertain'",
            params![why.map(|(_, text)| text), account, folder, id],
        )?;
        if updated == 0 {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    /// Refused intents the user has not dismissed yet, oldest first.
    pub fn refused(&self, scope: Scope) -> Result<Vec<(Operation, Refusal)>> {
        let mut stmt = self.db.prepare(
            "SELECT id,payload,refusal FROM intent
            WHERE account=? AND scope=? AND state='refused' ORDER BY seq",
        )?;
        let key = [scope.account.to_be_bytes(), scope.id.to_be_bytes()];
        let refused = stmt.query_map(key, |r| {
            let why: String = r.get(2)?;
            let (refusal, _) = REFUSALS
                .into_iter()
                .find(|(_, text)| *text == why)
                .ok_or(rusqlite::Error::InvalidQuery)?;
            let (id, payload) = (r.get(0)?, r.get(1)?);
            Ok((Operation { id, payload }, refusal))
        })?;
        Ok(refused.collect::<rusqlite::Result<_>>()?)
    }

    /// How many of an account's intents were refused.
    pub fn given_up(&self, account: u64) -> Result<u32> {
        Ok(self.db.query_row(
            "SELECT count(*) FROM intent WHERE account=? AND state='refused'",
            [account.to_be_bytes()],
            |r| r.get(0),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::BTreeMap,
        iter, slice, thread,
        time::{Duration, Instant},
    };

    /// Text and marks of each message.
    type Model = BTreeMap<String, (String, Marks)>;
    /// `None` deletes. No text changes only the marks.
    type Edits = [(String, Option<(Option<String>, Marks)>)];

    fn marks(flags: &[&str], mailboxes: &[&str]) -> Marks {
        let set = |names: &[&str]| names.iter().map(|&n| n.to_owned()).collect();
        Marks {
            flags: set(flags),
            mailboxes: set(mailboxes),
        }
    }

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
        let gone = "DELETE FROM message WHERE NOT EXISTS(SELECT 1 FROM message m
            WHERE m.account=? AND m.scope=? AND m.remote_id=?) AND local_id=?";
        assert!(plan(&store, gone).contains("(account=? AND scope=? AND remote_id=?)"));
        let next = plan(&store, crate::content::TEXTLESS);
        assert!(
            next.contains("INDEX textless") && !next.contains("ORDER BY"),
            "{next}"
        );
        let old = plan(&store, crate::content::EXPIRED);
        assert!(old.contains("INDEX expiring"), "{old}");
        for sql in [DROP_FUTURE, EXPIRE, EXTEND, REMARK, STORED] {
            let plan = plan(&store, sql);
            let unique = plan.contains("sqlite_autoindex_message_1");
            let slow = plan.contains("INDEX dead") || plan.contains("TEMP B-TREE");
            assert!(unique && !slow, "{plan}");
        }
        let clean = plan(&store, CLEAN);
        assert!(clean.contains("INDEX dead"), "{clean}");
        // As the triggers on `message` find their rows.
        let triggered = "UPDATE placed SET seen=? WHERE received=? AND message=?
            AND mailbox IN (SELECT mailbox FROM place WHERE message=?)";
        let list = "SELECT received,message FROM placed WHERE mailbox=? AND born<=? AND seen>=?
            ORDER BY received DESC,message DESC";
        for (sql, seek) in [
            (
                triggered,
                "PRIMARY KEY (mailbox=? AND received=? AND message=?)",
            ),
            (triggered, "m USING INTEGER PRIMARY KEY (rowid=?)"),
            (triggered, "(account=? AND scope=?)"),
            (list, "PRIMARY KEY (mailbox=?)"),
        ] {
            let plan = plan(&store, sql);
            assert!(plan.contains(seek) && !plan.contains("SCAN"), "{plan}");
            assert!(!plan.contains("ORDER BY"), "{plan}");
        }
    }

    /// Differs with the text, so that a stale one shows.
    fn envelope(body: &str) -> Envelope {
        Envelope {
            sender: format!("{body}@example.test"),
            subject: format!("about {body}"),
            received: body.bytes().map(i64::from).sum::<i64>() % 3,
        }
    }

    /// The mailbox, time and ID of everything a reader finds in `placed`, newest first.
    fn placed(store: &Store, scope: Scope) -> Vec<(String, i64, String)> {
        let sql = "SELECT b.remote,p.received,m.remote_id FROM mailbox b
            JOIN placed p ON p.mailbox=b.id JOIN message m ON m.local_id=p.message
            JOIN scope s ON s.account=b.account AND s.id=b.scope
            WHERE b.account=? AND b.scope=? AND p.born<=s.visible AND p.seen>=s.visible
            ORDER BY b.remote,p.received DESC,m.remote_id";
        let key = [scope.account.to_be_bytes(), scope.id.to_be_bytes()];
        let mut stmt = store.db.prepare(sql).unwrap();
        let rows = stmt.query_map(key, |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
        rows.unwrap().map(|row| row.unwrap()).collect()
    }

    fn edit(model: &mut Model, page: &Edits) {
        for (id, new) in page {
            match new {
                Some((Some(body), marks)) => {
                    model.insert(id.clone(), (body.clone(), marks.clone()));
                }
                Some((None, marks)) => model.get_mut(id).unwrap().1 = marks.clone(),
                None => drop(model.remove(id)),
            }
        }
    }

    fn visible(store: &Store, scope: Scope) -> Vec<(String, (String, Marks))> {
        let split = |names: String| names.split_whitespace().map(str::to_owned).collect();
        let key = [scope.account.to_be_bytes(), scope.id.to_be_bytes()];
        store
            .db
            .prepare(
                "SELECT remote_id,body,flags,mailboxes,sender,subject,received FROM message m
                JOIN message_text ON message=local_id
                JOIN scope s ON s.account=m.account AND s.id=m.scope WHERE m.account=? AND m.scope=?
                AND born<=visible AND seen>=visible ORDER BY remote_id",
            )
            .unwrap()
            .query_map(key, |r| {
                let marks = Marks {
                    flags: split(r.get(2)?),
                    mailboxes: split(r.get(3)?),
                };
                let body: String = r.get(1)?;
                let found = Envelope {
                    sender: r.get(4)?,
                    subject: r.get(5)?,
                    received: r.get(6)?,
                };
                assert_eq!(found, envelope(&body));
                Ok((r.get(0)?, (body, marks)))
            })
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
        let (mut marked, mut texts) = (0, 0);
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
            // Messages that must still have the text fetched for them.
            let mut fetched = BTreeSet::new();
            for step in 0..60 {
                let mut page: Vec<_> = (0..1 + random(3))
                    .map(|_| {
                        let id = format!("m{}", random(5));
                        let marks = marks(
                            &["$flagged", "$seen"][random(3) as usize..],
                            &["inbox"][random(2) as usize..],
                        );
                        let put = |body| (Some(format!("w{body}")), marks);
                        (id, (random(4) > 0).then(|| put(random(3))))
                    })
                    .collect();
                let kind = random(10);
                if kind <= 5 && synced {
                    // Mark a message that exists once the rest of the page is in.
                    let mut after = shown.clone();
                    edit(&mut after, &page);
                    if after.contains_key(&page[0].0) {
                        let marks = marks(&[["$draft", "$seen"][random(2) as usize]], &["sent"]);
                        page.push((page[0].0.clone(), Some((None, marks))));
                        marked += 1;
                    }
                }
                let envelopes: Vec<_> = page
                    .iter()
                    .map(|(_, new)| match new {
                        Some((Some(body), _)) => envelope(body),
                        _ => Envelope::default(),
                    })
                    .collect();
                let changes: Vec<_> = page
                    .iter()
                    .zip(&envelopes)
                    .map(|((id, new), envelope)| match new {
                        Some((Some(body), marks)) => Change::Put {
                            id,
                            body,
                            envelope,
                            marks,
                        },
                        Some((None, marks)) => Change::Mark { id, marks },
                        None => Change::Delete { id },
                    })
                    .collect();
                let base = store.checkpoint(scope).unwrap();
                let token = format!("t{step}");
                match (kind, synced) {
                    (0..=5, true) => {
                        store.apply(&base, Page::Delta(token), &changes).unwrap();
                        for (id, new) in &page {
                            // Another text under the same ID may lose it, and so may a deletion.
                            let same = |body| shown.get(id).is_some_and(|(old, _)| old == body);
                            if !matches!(new, Some((None, _)))
                                && !matches!(new, Some((Some(body), _)) if same(body))
                            {
                                fetched.remove(id);
                            }
                            edit(&mut shown, slice::from_ref(&(id.clone(), new.clone())));
                        }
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
                        fetched.retain(|id| shown.contains_key(id));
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
                if let Some(id) = store.textless(scope, 1).unwrap().pop() {
                    let text = crate::Text {
                        body: format!("fetched {id}"),
                        ..Default::default()
                    };
                    let kept = store.keep_text(scope, &id, Some(&text), Duration::ZERO, false);
                    assert_eq!(kept, Ok(true));
                    fetched.insert(id);
                }
                let mut found = store.search(scope, "fetched").unwrap();
                found.sort();
                let lost = fetched.iter().find(|id| !found.contains(id));
                assert_eq!(lost, None, "seed {seed} step {step}");
                assert!(found.iter().all(|id| shown.contains_key(id)));
                texts += found.len();
                let model: Vec<_> = shown.clone().into_iter().collect();
                assert_eq!(visible(&store, scope), model, "seed {seed} step {step}");
                let mut lists: Vec<_> = model
                    .iter()
                    .flat_map(|(id, (body, marks))| {
                        let names = marks.mailboxes.iter().cloned();
                        let own = marks.mailboxes.is_empty().then(String::new);
                        let received = envelope(body).received;
                        names
                            .chain(own)
                            .map(move |name| (name, received, id.clone()))
                    })
                    .collect();
                lists.sort_by(|a, b| (&a.0, b.1, &a.2).cmp(&(&b.0, a.1, &b.2)));
                assert_eq!(placed(&store, scope), lists, "seed {seed} step {step}");
                let mut walk: Vec<(String, Marks)> = Vec::new();
                loop {
                    let after = walk.last().map_or("", |(id, _)| id);
                    let window = store.stored(scope, after, 2).unwrap();
                    if window.is_empty() {
                        break;
                    }
                    walk.extend(window);
                }
                let marks = model.iter().map(|(id, (_, marks))| (id, marks));
                assert!(marks.eq(walk.iter().map(|(id, marks)| (id, marks))));
                // What was fetched has the sender and subject of the first text of an ID.
                let mut found = store.search(scope, "body:w1").unwrap();
                found.sort();
                let expected: Vec<_> = shown
                    .iter()
                    .filter(|(_, (body, _))| body == "w1")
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
            for (id, (_, marks)) in &model {
                assert_eq!(store.marks(scope, id).unwrap().as_ref(), Some(marks));
            }
            assert_eq!(
                (visible(&store, scope), rows),
                (model.clone(), model.len() as i64)
            );
        }
        store
            .db
            .execute_batch(
                "INSERT INTO search(search) VALUES('integrity-check');
                INSERT INTO search_text(search_text,rank) VALUES('integrity-check',1);",
            )
            .unwrap();
        println!(
            "published {published}, abandoned {abandoned}, deltas {deltas}, cleaned while scanning {overlapping}"
        );
        assert!(published > 100 && abandoned > 50 && deltas > 300 && overlapping > 100);
        assert!(marked > 300 && texts > 1000, "{marked} {texts}");
        // Each message has its text and no text outlives its message.
        let count = |table: &str| -> i64 {
            let sql = format!("SELECT count(*) FROM {table}");
            store.db.query_row(&sql, [], |r| r.get(0)).unwrap()
        };
        assert_eq!(count("message"), count("message_text"));
        assert_eq!(count("placed"), count("place"));
        assert_eq!(count("content"), count("message WHERE fetched=1"));
        let known = "JOIN content USING(account,scope,remote_id) WHERE fetched=1";
        assert_eq!(count("content"), count(&format!("message {known}")));
        assert!(count("placed") > 50);
    }

    #[test]
    fn a_mark_writes_neither_the_text_nor_its_index() {
        let (_tmp, mut store) = open();
        let scope = Scope { account: 1, id: 1 };
        let base = store.checkpoint(scope).unwrap();
        let (body, unread) = ("canary ".repeat(1000), marks(&[], &["inbox"]));
        let put = Change::Put {
            id: "1",
            body: &body,
            envelope: &Envelope::default(),
            marks: &unread,
        };
        let base = store
            .apply(&base, Page::Complete("s1".into()), &[put])
            .unwrap();
        // Any write to the text, and with it the index, now fails.
        store
            .db
            .execute_batch(
                "CREATE TEMP TRIGGER t1 BEFORE UPDATE ON message_text BEGIN SELECT raise(ABORT,''); END;
                CREATE TEMP TRIGGER t2 BEFORE DELETE ON message_text BEGIN SELECT raise(ABORT,''); END;
                CREATE TEMP TRIGGER t3 BEFORE INSERT ON message_text BEGIN SELECT raise(ABORT,''); END;",
            )
            .unwrap();
        let seen = marks(&["$seen"], &["archive", "inbox"]);
        let mark = |id| Change::Mark { id, marks: &seen };
        let base = store
            .apply(&base, Page::Delta("s2".into()), &[mark("1")])
            .unwrap();
        assert_eq!(store.marks(scope, "1").unwrap(), Some(seen.clone()));
        assert_eq!(store.search(scope, "canary").unwrap(), ["1"]);

        // Nothing of a refused page stays: an unknown message, a name with a space.
        let spaced = marks(&["two words"], &[]);
        let bad = Change::Mark {
            id: "1",
            marks: &spaced,
        };
        for (change, error) in [(mark("2"), Error::Conflict), (bad, Error::InvalidInput)] {
            let page = [
                Change::Mark {
                    id: "1",
                    marks: &unread,
                },
                change,
            ];
            let refused = store.apply(&base, Page::Delta("s3".into()), &page);
            assert_eq!(refused.err(), Some(error));
            assert_eq!(store.marks(scope, "1").unwrap(), Some(seen.clone()));
        }
        // A scan must bring the text.
        let base = store.apply(&base, Page::Reset, &[]).unwrap();
        let scan = store.apply(&base, Page::Complete("s3".into()), &[mark("1")]);
        assert_eq!(scan.err(), Some(Error::InvalidInput));
        // A message the scan did not find is gone, though its row still waits for cleanup.
        let base = store
            .apply(&base, Page::Complete("s3".into()), &[])
            .unwrap();
        let gone = store.apply(&base, Page::Delta("s4".into()), &[mark("1")]);
        assert_eq!(gone.err(), Some(Error::Conflict));
    }

    #[test]
    fn a_scan_replaces_a_message_whose_envelope_changed() {
        let (_tmp, mut store) = open();
        let scope = store.bind(1, "INBOX").unwrap();
        let first = envelope("a");
        let others = [
            Envelope {
                sender: "b".into(),
                ..first.clone()
            },
            Envelope {
                subject: "b".into(),
                ..first.clone()
            },
            Envelope {
                received: 77,
                ..first.clone()
            },
        ];
        for new in [&first, &first].into_iter().chain(&others) {
            let base = store.checkpoint(scope).unwrap();
            let base = store.apply(&base, Page::Reset, &[]).unwrap();
            let put = Change::Put {
                id: "1",
                body: "same",
                envelope: new,
                marks: &Marks::default(),
            };
            store
                .apply(&base, Page::Complete("s".into()), &[put])
                .unwrap();
            while store.clean(50).unwrap() {}
            let found =
                store
                    .db
                    .query_row("SELECT sender,subject,received FROM message", [], |r| {
                        Ok(Envelope {
                            sender: r.get(0)?,
                            subject: r.get(1)?,
                            received: r.get(2)?,
                        })
                    });
            assert_eq!(found.as_ref(), Ok(new));
            assert_eq!(
                placed(&store, scope),
                [("".into(), new.received, "1".into())]
            );
        }
    }

    #[test]
    fn mailboxes_get_names_and_roles() {
        let (_tmp, mut store) = open();
        let scope = store.bind(1, "account").unwrap();
        let place = |remote: &str, name: &str, role: Option<&str>| Place {
            remote: remote.into(),
            name: name.into(),
            role: role.map(str::to_owned),
        };
        let named = |store: &Store| -> Vec<Place> {
            let mut stmt = store
                .db
                .prepare("SELECT remote,name,role FROM mailbox ORDER BY remote")
                .unwrap();
            let rows = stmt.query_map([], |r| {
                Ok(Place {
                    remote: r.get(0)?,
                    name: r.get(1)?,
                    role: r.get(2)?,
                })
            });
            rows.unwrap().map(|row| row.unwrap()).collect()
        };
        // A message can arrive before its mailbox has a name.
        let base = store.checkpoint(scope).unwrap();
        let put = Change::Put {
            id: "1",
            body: "",
            envelope: &envelope("a"),
            marks: &marks(&[], &["m1", "m2"]),
        };
        store
            .apply(&base, Page::Complete("s".into()), &[put])
            .unwrap();
        assert_eq!(
            named(&store),
            [place("m1", "m1", None), place("m2", "m2", None)]
        );
        let first = [
            place("m1", "In box", Some("inbox")),
            place("m3", "Sent", Some("sent")),
        ];
        store.describe(scope, &first).unwrap();
        let writes = store.db.total_changes();
        store.describe(scope, &first).unwrap();
        assert_eq!(store.db.total_changes(), writes);
        store
            .describe(scope, &[place("m1", "In box", None)])
            .unwrap();
        assert_eq!(
            named(&store),
            [
                place("m1", "In box", None),
                place("m2", "m2", None),
                place("m3", "Sent", Some("sent"))
            ]
        );
        // The server lists only one of them, and later none.
        let spam = [first[1].clone(), place("m4", "Spam", Some("junk"))];
        store.describe(scope, &spam).unwrap();
        store.retire(scope, &[place("m3", "", None)]).unwrap();
        let roles = |store: &Store| named(store).into_iter().filter_map(|p| p.role).collect();
        let found: Vec<_> = roles(&store);
        assert_eq!(found, ["sent", "junk"]);
        store.retire(scope, &[]).unwrap();
        let writes = store.db.total_changes();
        store.retire(scope, &[]).unwrap();
        assert_eq!(store.db.total_changes(), writes);
        // Or its pictures would be loaded.
        let found: Vec<_> = roles(&store);
        assert_eq!(found, ["junk"]);
        let refused = store.describe(scope, &[place("m 1", "x", None)]);
        assert_eq!(refused, Err(Error::InvalidInput));
        assert_eq!(placed(&store, scope).len(), 2);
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
        let (blank, none) = (Envelope::default(), Marks::default());
        for (n, page) in items.chunks(125).enumerate() {
            let changes: Vec<_> = page
                .iter()
                .map(|(id, body)| Change::Put {
                    id,
                    body,
                    envelope: &blank,
                    marks: &none,
                })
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
