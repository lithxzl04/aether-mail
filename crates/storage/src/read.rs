//! A second, read-only connection to an unlocked profile, so that a list never waits for the
//! storage thread (ADR-0018). It sees what is committed, and only what the scopes have published.
use crate::{
    Attachment, Envelope, Error, Interrupter, Origin, Result, Sender,
    account::senders,
    flag::{overlay, waiting},
    moving::hidden,
    sync::split,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params_from_iter};
use std::{
    cmp::Reverse,
    collections::{BTreeSet, HashSet},
    iter,
    path::Path,
};

/// Most mailboxes in one order.
const MERGED: usize = 100;

/// Drop it before the store. The last one to close tidies up the write-ahead log, and this one
/// may not write.
pub struct Reader {
    pub(crate) db: Connection,
}

/// A mailbox of some account.
#[derive(Debug, PartialEq, Eq)]
pub struct Listed {
    pub id: i64,
    pub account: u64,
    pub name: String,
    /// See [`crate::Place::role`].
    pub role: Option<String>,
}

/// Where a message stands in an order: when it was received, and its number. A number can be used
/// again for another message, so it is only good for showing one.
pub type Spot = (i64, i64);

/// How much of a message's text is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// It was not fetched yet.
    Waiting,
    Whole,
    /// Only its beginning.
    Cut,
    Unreadable,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Shown {
    /// If it is `Waiting` or `Unreadable`, what came with the list.
    pub text: String,
    pub state: State,
    /// Whether there is HTML of it too, here or on the server.
    pub html: bool,
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Row {
    pub id: i64,
    pub account: u64,
    /// The scope and the server's name for the message, which [`crate::Store::set_flag`] needs.
    pub folder: u64,
    pub remote: String,
    pub envelope: Envelope,
    /// At least one attachment is known from the locally stored content.
    pub attached: bool,
    /// With the changes that wait to be sent.
    pub flags: BTreeSet<String>,
}

impl Reader {
    pub(crate) fn open(dir: &Path, key: &str) -> Result<Self> {
        let db = Connection::open_with_flags(
            dir.join("profile.db"),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.key(Some("main"), key, false)?;
        db.execute_batch("PRAGMA temp_store=MEMORY; PRAGMA query_only=ON;")?;
        db.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))?;
        Ok(Self { db })
    }

    pub fn interrupter(&self) -> Interrupter {
        Interrupter(self.db.get_interrupt_handle())
    }

    pub fn senders(&self) -> Result<Vec<Sender>> {
        senders(&self.db)
    }

    pub fn mailboxes(&self) -> Result<Vec<Listed>> {
        let mut stmt = self
            .db
            .prepare("SELECT id,account,name,role FROM mailbox ORDER BY account,id")?;
        let mailboxes = stmt.query_map([], |r| {
            Ok(Listed {
                id: r.get(0)?,
                account: u64::from_be_bytes(r.get(1)?),
                name: r.get(2)?,
                role: r.get(3)?,
            })
        })?;
        Ok(mailboxes.collect::<rusqlite::Result<_>>()?)
    }

    /// The messages of some mailboxes, newest first and each once, without those that are about to
    /// leave them. Starts after `after`, and says where to go on if there may be more than `limit`.
    /// Unknown mailboxes are empty.
    pub fn order(
        &mut self,
        mailboxes: &[i64],
        after: Option<Spot>,
        limit: usize,
    ) -> Result<(Vec<Spot>, Option<Spot>)> {
        let bound = i64::try_from(limit).map_err(|_| Error::InvalidInput)?;
        let mailboxes: BTreeSet<_> = mailboxes.iter().copied().collect();
        if bound == 0 || mailboxes.len() > MERGED {
            return Err(Error::InvalidInput);
        }
        let (time, id) = after.unwrap_or((i64::MAX, i64::MAX));
        // Between two statements a scan could be published.
        let tx = self.db.transaction()?;
        let mut parts = Vec::new();
        let mut values = Vec::new();
        for &mailbox in &mailboxes {
            let visible: Option<i64> = tx
                .prepare(
                    "SELECT visible FROM scope s JOIN mailbox b ON s.account=b.account
                    AND s.id=b.scope WHERE b.id=?",
                )?
                .query_row([mailbox], |r| r.get(0))
                .optional()?;
            if let Some(visible) = visible {
                parts.push(
                    "SELECT received,message FROM placed WHERE mailbox=? AND born<=? AND seen>=?
                    AND (received,message)<(?,?)",
                );
                values.extend([mailbox, visible, visible, time, id]);
            }
        }
        if parts.is_empty() {
            return Ok((Vec::new(), None));
        }
        // SQLite merges the parts, which are sorted already.
        let sql = parts.join(" UNION ALL ") + " ORDER BY 1 DESC,2 DESC LIMIT ?";
        let mut stmt = tx.prepare(&sql)?;
        let spots = stmt.query_map(
            params_from_iter(values.into_iter().chain(iter::once(bound))),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut spots: Vec<Spot> = spots.collect::<rusqlite::Result<_>>()?;
        let next = spots.last().copied().filter(|_| spots.len() == limit);
        // One that is in several of the mailboxes.
        spots.dedup();
        let hidden = hidden(&tx, &mailboxes)?;
        spots.retain(|(_, id)| !hidden.contains(id));
        Ok((spots, next))
    }

    /// The same messages by a key of what the list shows of them, and the newest first where that
    /// is the same.
    // shortcut: reads every message each time. Store the keys once someone has a million.
    pub fn sorted(
        &mut self,
        mailboxes: &[i64],
        key: impl Fn(&Envelope, &BTreeSet<String>) -> String,
    ) -> Result<Vec<i64>> {
        let mailboxes: BTreeSet<_> = mailboxes.iter().copied().collect();
        if mailboxes.len() > MERGED {
            return Err(Error::InvalidInput);
        }
        let tx = self.db.transaction()?;
        let waiting = waiting(&tx)?;
        // Those that are listed already, because one can be in several of the mailboxes.
        let mut left_out: HashSet<_> = hidden(&tx, &mailboxes)?.into_iter().collect();
        let mut stmt = tx.prepare(
            "SELECT m.local_id,m.sender,m.subject,m.received,m.flags,m.account,m.scope,m.remote_id
            FROM mailbox b JOIN scope s ON s.account=b.account AND s.id=b.scope
            JOIN placed p ON p.mailbox=b.id AND p.born<=s.visible AND p.seen>=s.visible
            JOIN message m ON m.local_id=p.message WHERE b.id=?",
        )?;
        let mut found = Vec::new();
        for mailbox in mailboxes {
            let mut rows = stmt.query([mailbox])?;
            while let Some(r) = rows.next()? {
                let id: i64 = r.get(0)?;
                if !left_out.insert(id) {
                    continue;
                }
                let envelope = Envelope {
                    sender: r.get(1)?,
                    subject: r.get(2)?,
                    received: r.get(3)?,
                };
                let mut flags = split(r.get(4)?);
                overlay(&mut flags, waiting.get(&(r.get(5)?, r.get(6)?, r.get(7)?)));
                let time = Reverse((envelope.received, id));
                found.push((key(&envelope, &flags), time));
            }
        }
        found.sort_unstable();
        Ok(found.into_iter().map(|(_, Reverse((_, id)))| id).collect())
    }

    /// Count unread messages in one deduplicated, visible page, including pending flags.
    pub fn unread(&mut self, messages: &[i64]) -> Result<usize> {
        let tx = self.db.transaction()?;
        let waiting = waiting(&tx)?;
        let mut count = 0;
        for part in messages.chunks(500) {
            let slots = vec!["?"; part.len()].join(",");
            let visible = format!(
                "FROM message m JOIN scope s ON s.account=m.account AND s.id=m.scope
                WHERE local_id IN ({slots}) AND born<=visible AND seen>=visible"
            );
            if waiting.is_empty() {
                // Flags are space-separated tokens (sync::joined).
                let sql =
                    format!("SELECT count(*) {visible} AND instr(' '||flags||' ', ' $seen ')=0");
                count +=
                    tx.query_row(&sql, params_from_iter(part), |r| r.get::<_, u32>(0))? as usize;
            } else {
                let sql = format!("SELECT flags,m.account,m.scope,m.remote_id {visible}");
                let mut stmt = tx.prepare(&sql)?;
                let mut rows = stmt.query(params_from_iter(part))?;
                while let Some(row) = rows.next()? {
                    let mut flags = split(row.get(0)?);
                    overlay(
                        &mut flags,
                        waiting.get(&(row.get(1)?, row.get(2)?, row.get(3)?)),
                    );
                    count += usize::from(!flags.contains("$seen"));
                }
            }
        }
        Ok(count)
    }

    /// What a list shows. Leaves out messages that are gone.
    pub fn rows(&mut self, messages: &[i64]) -> Result<Vec<Row>> {
        // Or a change could be confirmed between the two statements, and show in neither.
        let tx = self.db.transaction()?;
        let waiting = waiting(&tx)?;
        let mut stmt = tx.prepare(
            "SELECT m.account,sender,subject,received,flags,m.scope,remote_id,
                EXISTS(SELECT 1 FROM content c JOIN attachment a ON a.content=c.id
                    WHERE c.account=m.account AND c.scope=m.scope AND c.remote_id=m.remote_id)
            FROM message m
            JOIN scope s ON s.account=m.account AND s.id=m.scope
            WHERE local_id=? AND born<=visible AND seen>=visible",
        )?;
        let mut rows = Vec::with_capacity(messages.len());
        for &id in messages {
            let row = stmt.query_row([id], |r| {
                let key = (r.get(0)?, r.get(5)?, r.get(6)?);
                let mut flags = split(r.get(4)?);
                overlay(&mut flags, waiting.get(&key));
                let (account, folder, remote) = key;
                Ok(Row {
                    id,
                    account: u64::from_be_bytes(account),
                    folder: u64::from_be_bytes(folder),
                    remote,
                    attached: r.get(7)?,
                    envelope: Envelope {
                        sender: r.get(1)?,
                        subject: r.get(2)?,
                        received: r.get(3)?,
                    },
                    flags,
                })
            });
            rows.extend(row.optional()?);
        }
        Ok(rows)
    }

    /// How many changes were given up, and what [`crate::Store::dismiss`] needs once the user
    /// knows.
    pub fn refused(&self) -> Result<(u32, i64)> {
        Ok(self.db.query_row(
            "SELECT count(*),coalesce(max(seq),0) FROM intent WHERE state='refused'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    /// What there is to read of a message, or `None` if it is gone.
    pub fn text(&self, message: i64) -> Result<Option<Shown>> {
        // Both questions have to see the same state.
        let tx = self.db.unchecked_transaction()?;
        let mut stmt = tx.prepare(
            "SELECT coalesce(c.body,t.body),c.id,c.body IS NULL,c.cut,coalesce(c.html,0)
            FROM message_text t JOIN message m ON local_id=t.message
            LEFT JOIN content c ON c.account=m.account AND c.scope=m.scope
            AND c.remote_id=m.remote_id
            JOIN scope s ON s.account=m.account AND s.id=m.scope
            WHERE local_id=? AND born<=visible AND seen>=visible",
        )?;
        let found = stmt.query_row([message], |r| {
            let content: Option<i64> = r.get(1)?;
            let state = match content {
                None => State::Waiting,
                Some(_) if r.get(2)? => State::Unreadable,
                Some(_) if r.get(3)? => State::Cut,
                Some(_) => State::Whole,
            };
            Ok((r.get(0)?, state, content, r.get(4)?))
        });
        let Some((text, state, content, html)) = found.optional()? else {
            return Ok(None);
        };
        let mut stmt =
            tx.prepare("SELECT name,kind,size FROM attachment WHERE content=? ORDER BY ordinal")?;
        let attachments = stmt.query_map([content], |r| {
            Ok(Attachment {
                name: r.get(0)?,
                kind: r.get(1)?,
                size: u64::try_from(r.get::<_, i64>(2)?).ok(),
            })
        })?;
        Ok(Some(Shown {
            text,
            state,
            html,
            attachments: attachments.collect::<rusqlite::Result<_>>()?,
        }))
    }

    /// What a reply needs of a message. `None` if it is gone, or was fetched before Aether kept
    /// this, which [`crate::Store::lacking`] knows.
    pub fn origin(&self, message: i64) -> Result<Option<Origin>> {
        let origin = self.db.query_row(
            "SELECT o.id,o.refs,o.author,o.recipients,o.copied FROM message m
            JOIN content c ON c.account=m.account AND c.scope=m.scope AND c.remote_id=m.remote_id
            JOIN origin o ON o.content=c.id JOIN scope s ON s.account=m.account AND s.id=m.scope
            WHERE local_id=? AND born<=visible AND seen>=visible",
            [message],
            |r| {
                Ok(Origin {
                    id: r.get(0)?,
                    references: r.get(1)?,
                    author: r.get(2)?,
                    to: r.get(3)?,
                    cc: r.get(4)?,
                })
            },
        );
        Ok(origin.optional()?)
    }

    /// The HTML of a message, as its sender wrote it. `None` if it has none or if that is not
    /// kept any more, which [`crate::Store::lacking`] tells apart.
    pub fn html(&self, message: i64) -> Result<Option<String>> {
        let html = self.db.query_row(
            "SELECT h.body FROM message m JOIN content c ON c.account=m.account
            AND c.scope=m.scope AND c.remote_id=m.remote_id JOIN content_html h ON h.content=c.id
            JOIN scope s ON s.account=m.account AND s.id=m.scope
            WHERE local_id=? AND born<=visible AND seen>=visible",
            [message],
            |r| r.get(0),
        );
        Ok(html.optional()?)
    }

    /// Whether a message is in a folder for spam.
    pub fn junk(&self, message: i64) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM place p JOIN mailbox b ON b.id=p.mailbox
                WHERE p.message=? AND b.role='junk')",
            [message],
            |r| r.get(0),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Change, Marks, Page, Place, Store, Text};
    use aether_core::Scope;
    use std::time::Duration;

    const PASS: &str = "synthetic reader test";

    fn open() -> (tempfile::TempDir, Store, Reader) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        Store::create(&dir, PASS).unwrap();
        let (store, reader) = Store::unlock_for_reading(&dir, PASS).unwrap();
        (tmp, store, reader)
    }

    /// Message `n` arrived at `times[n]` and is in the mailboxes.
    fn fill(store: &mut Store, scope: Scope, times: &[i64], mailboxes: &[&str]) {
        let marks = Marks {
            flags: ["$seen".to_owned()].into(),
            mailboxes: mailboxes.iter().map(|&name| name.to_owned()).collect(),
        };
        let messages: Vec<_> = times
            .iter()
            .enumerate()
            .map(|(n, &received)| {
                let envelope = Envelope {
                    sender: format!("s{n}"),
                    subject: format!("t{n}"),
                    received,
                };
                (n.to_string(), envelope)
            })
            .collect();
        let puts: Vec<_> = messages
            .iter()
            .map(|(id, envelope)| Change::Put {
                id,
                body: &envelope.subject,
                envelope,
                marks: &marks,
            })
            .collect();
        let base = store.checkpoint(scope).unwrap();
        let base = store.apply(&base, Page::Reset, &[]).unwrap();
        store
            .apply(&base, Page::Complete("s".into()), &puts)
            .unwrap();
    }

    fn times(spots: &[Spot]) -> Vec<i64> {
        spots.iter().map(|(time, _)| *time).collect()
    }

    #[test]
    fn spam_is_known_by_its_folder() {
        let (_tmp, mut store, mut reader) = open();
        let folder = store.bind(1, "Spam").unwrap();
        let account = store.bind(2, "account").unwrap();
        fill(&mut store, folder, &[1], &[]);
        fill(&mut store, account, &[2], &["in", "bad"]);
        let place = |remote: &str, role: &str| Place {
            remote: remote.into(),
            name: remote.into(),
            role: Some(role.into()),
        };
        store.describe(folder, &[place("", "junk")]).unwrap();
        let junk = |reader: &mut Reader| {
            let all: Vec<_> = reader.mailboxes().unwrap().iter().map(|b| b.id).collect();
            let (spots, _) = reader.order(&all, None, 9).unwrap();
            let junk = spots.iter().map(|(_, id)| reader.junk(*id).unwrap());
            junk.collect::<Vec<_>>()
        };
        assert_eq!(junk(&mut reader), [false, true]);
        // One folder for spam is enough.
        let places = [place("in", "inbox"), place("bad", "junk")];
        store.describe(account, &places).unwrap();
        assert_eq!(junk(&mut reader), [true, true]);
        assert!(!reader.junk(99).unwrap());
    }

    #[test]
    fn several_mailboxes_make_one_order_in_pages() {
        let (_tmp, mut store, mut reader) = open();
        let first = store.bind(1, "INBOX").unwrap();
        let second = store.bind(2, "account").unwrap();
        fill(&mut store, first, &[50, 10, 30, 30], &[]);
        fill(&mut store, second, &[40, 30, 20], &["in", "work"]);
        let place = |remote: &str, role: Option<&str>| Place {
            remote: remote.into(),
            name: format!("name of {remote}"),
            role: role.map(str::to_owned),
        };
        let places = [place("in", Some("inbox")), place("empty", None)];
        store.describe(second, &places).unwrap();

        let listed = reader.mailboxes().unwrap();
        let shown = listed
            .iter()
            .map(|b| (b.account, &*b.name, b.role.as_deref()));
        assert_eq!(
            shown.collect::<Vec<_>>(),
            [
                (1, "", None),
                (2, "name of in", Some("inbox")),
                (2, "work", None),
                (2, "name of empty", None),
            ]
        );
        let all: Vec<_> = listed.iter().map(|b| b.id).collect();
        let (whole, next) = reader.order(&all, None, 100).unwrap();
        // Each once, though three of them are in two mailboxes.
        assert_eq!(times(&whole), [50, 40, 30, 30, 30, 20, 10]);
        assert_eq!(next, None);
        for limit in 1..12 {
            let (mut found, mut after) = (Vec::new(), None);
            loop {
                let (page, next) = reader.order(&all, after, limit).unwrap();
                assert!(page.len() <= limit);
                found.extend(page);
                // A page can end between the two places of one message.
                found.dedup();
                match next {
                    Some(_) => after = next,
                    None => break,
                }
            }
            assert_eq!(found, whole, "{limit}");
        }
        let (own, _) = reader.order(&[all[0], all[0], 99], None, 100).unwrap();
        assert_eq!(times(&own), [50, 30, 30, 10]);
        assert_eq!(reader.order(&[], None, 1), Ok((vec![], None)));
        for (mailboxes, limit) in [(0..101, 1), (0..1, 0)] {
            let mailboxes: Vec<_> = mailboxes.collect();
            let refused = reader.order(&mailboxes, None, limit);
            assert_eq!(refused, Err(Error::InvalidInput));
        }

        let ids: Vec<_> = whole.iter().map(|(_, id)| *id).collect();
        // With the same key for all, the time decides. Each message comes once here too.
        assert_eq!(reader.sorted(&all, |_, _| String::new()).unwrap(), ids);
        let by_sender = reader.sorted(&all, |envelope, _| envelope.sender.clone());
        let rows = reader.rows(&by_sender.unwrap()).unwrap();
        let shown = rows
            .iter()
            .map(|row| (&*row.envelope.sender, row.envelope.received));
        assert_eq!(
            shown.collect::<Vec<_>>(),
            [
                ("s0", 50),
                ("s0", 40),
                ("s1", 30),
                ("s1", 10),
                ("s2", 30),
                ("s2", 20),
                ("s3", 30)
            ]
        );
        let many: Vec<_> = (0..101).collect();
        let refused = reader.sorted(&many, |_, _| String::new());
        assert_eq!(refused, Err(Error::InvalidInput));

        let rows = reader.rows(&[ids[1], 999, ids[0]]).unwrap();
        let shown = rows.iter().map(|row| {
            let Envelope {
                sender,
                subject,
                received,
            } = &row.envelope;
            (row.id, row.account, &**sender, &**subject, *received)
        });
        assert_eq!(
            shown.collect::<Vec<_>>(),
            [(ids[1], 2, "s0", "t0", 40), (ids[0], 1, "s0", "t0", 50)]
        );
        assert!(rows[0].flags.contains("$seen"));
        let shown = |text: &str, state, attachments: &[Attachment]| {
            let (text, attachments) = (text.to_owned(), attachments.to_vec());
            Ok(Some(Shown {
                text,
                state,
                html: false,
                attachments,
            }))
        };
        assert_eq!(reader.text(ids[6]), shown("t1", State::Waiting, &[]));
        assert_eq!(reader.text(999).unwrap(), None);
        let row = reader.rows(&[ids[6]]).unwrap().remove(0);
        let scope = Scope {
            account: row.account,
            id: row.folder,
        };
        let files = [("a.png", Some(9)), ("b.pdf", None)].map(|(name, size)| Attachment {
            name: name.into(),
            kind: "x/y".into(),
            size,
        });
        let text = |body: &str, cut| Text {
            body: body.into(),
            cut,
            attachments: files.to_vec(),
            ..Text::default()
        };
        // One that cannot be read shows what came with the list, and can be read later.
        for (new, text, state) in [
            (None, "t1", State::Unreadable),
            (Some(text("half", true)), "half", State::Cut),
            (None, "half", State::Cut),
            (Some(text("whole", false)), "whole", State::Whole),
        ] {
            let kept = store.keep_text(scope, &row.remote, new.as_ref(), Duration::ZERO, false);
            assert_eq!(kept, Ok(true));
            let files = if text == "t1" { &[][..] } else { &files };
            assert_eq!(reader.text(ids[6]), shown(text, state, files));
            assert_eq!(
                reader.rows(&[ids[6]]).unwrap()[0].attached,
                !files.is_empty()
            );
        }
        assert_eq!(reader.origin(ids[6]), Ok(Some(Origin::default())));
        assert_eq!(reader.origin(ids[5]), Ok(None));
        let part = |name: &str| format!("{name}@example.test");
        let answered = Text {
            origin: Origin {
                id: part("id"),
                references: part("references"),
                author: part("author"),
                to: part("to"),
                cc: part("cc"),
            },
            ..text("whole", false)
        };
        let kept = store.keep_text(scope, &row.remote, Some(&answered), Duration::ZERO, false);
        assert_eq!(kept, Ok(true));
        assert_eq!(reader.origin(ids[6]), Ok(Some(answered.origin)));
    }

    #[test]
    fn a_scan_shows_only_once_it_is_published() {
        let (_tmp, mut store, mut reader) = open();
        let scope = store.bind(1, "INBOX").unwrap();
        fill(&mut store, scope, &[1, 2], &[]);
        let mailbox = [reader.mailboxes().unwrap()[0].id];
        let (before, _) = reader.order(&mailbox, None, 9).unwrap();
        let base = store.checkpoint(scope).unwrap();
        let base = store.apply(&base, Page::Reset, &[]).unwrap();
        let envelope = Envelope {
            received: 3,
            ..Envelope::default()
        };
        let put = Change::Put {
            id: "new",
            body: "new",
            envelope: &envelope,
            marks: &Marks::default(),
        };
        let base = store.apply(&base, Page::More("a".into()), &[put]).unwrap();
        assert_eq!(reader.order(&mailbox, None, 9).unwrap().0, before);
        store.apply(&base, Page::Complete("b".into()), &[]).unwrap();
        let (after, _) = reader.order(&mailbox, None, 9).unwrap();
        assert_eq!(times(&after), [3]);
        // Replaced, but not cleaned up yet.
        assert_eq!(reader.rows(&[before[0].1]).unwrap(), []);
        assert_eq!(reader.text(before[0].1).unwrap(), None);
    }

    #[test]
    fn a_running_question_can_be_interrupted() {
        let (_tmp, _store, reader) = open();
        let interrupter = reader.interrupter();
        let stop = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            interrupter.interrupt();
        });
        let endless = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n)
            SELECT count(*) FROM n";
        let stopped = reader.db.query_row(endless, [], |r| r.get::<_, i64>(0));
        let code = stopped.unwrap_err().sqlite_error_code();
        assert_eq!(code, Some(rusqlite::ErrorCode::OperationInterrupted));
        stop.join().unwrap();
    }

    #[test]
    fn a_reader_cannot_write() {
        let (_tmp, _store, reader) = open();
        for sql in [
            "DELETE FROM scope",
            "PRAGMA query_only=OFF; DELETE FROM scope",
        ] {
            assert!(reader.db.execute_batch(sql).is_err());
        }
    }
}
