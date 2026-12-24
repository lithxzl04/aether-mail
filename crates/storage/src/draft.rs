//! What the user writes, until every recipient has it (ADR-0026). A draft stays when it is sent, so
//! that it can be corrected if a server refuses it.
use crate::{
    Error, Outgoing, Reader, RecipientState, RecipientStatus, Resolution, Result, Store,
    outbox::{self, seconds},
};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

/// Largest text of a draft.
pub const MAX_BODY: usize = 1 << 20;
/// All files of a draft together. As base64 they still fit into [`crate::MAX_MESSAGE`].
pub const MAX_FILES: u64 = 35 << 20;
/// Largest address line, subject or list of references.
const MAX_LINE: usize = 64 << 10;
const FILES: i64 = 100;

/// What was typed. Nothing in it has to be valid before it is sent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub account: u64,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    /// The Message-ID that it answers, or empty.
    pub answers: String,
    /// The Message-IDs of the conversation, separated by spaces.
    pub references: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftFile {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub size: u64,
    /// All of its content is there.
    pub whole: bool,
}

/// A draft and how often it was saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub draft: Draft,
    pub revision: i64,
    pub files: Vec<DraftFile>,
}

/// A draft in a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    pub id: i64,
    pub account: u64,
    pub to: String,
    pub subject: String,
    /// In seconds since 1970.
    pub edited: i64,
}

/// A sent draft that is not done.
#[derive(Debug, PartialEq, Eq)]
pub struct Departing {
    pub heading: Heading,
    pub recipients: Vec<RecipientStatus>,
    /// The copy in the Sent folder was given up.
    pub uncopied: bool,
}

/// A submission `s` that needs neither the network nor the user any more.
const OVER: &str = "NOT EXISTS(SELECT 1 FROM submission_recipient WHERE submission=s.seq
    AND state NOT IN ('accepted','canceled')) AND NOT (s.copy='failed' OR s.copy='wanted'
    AND EXISTS(SELECT 1 FROM submission_recipient WHERE submission=s.seq AND state='accepted'))";
const HEADING: &str = "d.id,d.account,d.recipients,d.subject,d.edited";

fn heading(r: &Row<'_>) -> rusqlite::Result<Heading> {
    Ok(Heading {
        id: r.get(0)?,
        account: u64::from_be_bytes(r.get(1)?),
        to: r.get(2)?,
        subject: r.get(3)?,
        edited: r.get(4)?,
    })
}

/// Whether the draft can still be changed.
fn open(db: &Connection, draft: i64) -> Result<bool> {
    let sql =
        "SELECT EXISTS(SELECT 1 FROM draft WHERE id=? AND submission IS NULL AND gone IS NULL)";
    Ok(db.query_row(sql, [draft], |r| r.get(0))?)
}

fn files(db: &Connection, draft: i64) -> Result<Vec<DraftFile>> {
    let mut stmt = db.prepare(
        "SELECT id,name,kind,size,(SELECT coalesce(sum(length(data)),0) FROM draft_chunk
        WHERE file=f.id)=size FROM draft_file f WHERE draft=? ORDER BY id",
    )?;
    let files = stmt.query_map([draft], |r| {
        Ok(DraftFile {
            id: r.get(0)?,
            name: r.get(1)?,
            kind: r.get(2)?,
            size: r.get::<_, i64>(3)? as u64,
            whole: r.get(4)?,
        })
    })?;
    Ok(files.collect::<rusqlite::Result<_>>()?)
}

fn saved(db: &Connection, draft: i64) -> Result<Option<Saved>> {
    let found = db.query_row(
        "SELECT account,recipients,copied,hidden,subject,body,answers,refs,revision FROM draft
        WHERE id=? AND gone IS NULL",
        [draft],
        |r| {
            let draft = Draft {
                account: u64::from_be_bytes(r.get(0)?),
                to: r.get(1)?,
                cc: r.get(2)?,
                bcc: r.get(3)?,
                subject: r.get(4)?,
                body: r.get(5)?,
                answers: r.get(6)?,
                references: r.get(7)?,
            };
            Ok((draft, r.get(8)?))
        },
    );
    let Some((content, revision)) = found.optional()? else {
        return Ok(None);
    };
    Ok(Some(Saved {
        draft: content,
        revision,
        files: files(db, draft)?,
    }))
}

/// The submission of a sent draft, with its account and id.
fn sent(tx: &Transaction<'_>, draft: i64) -> Result<Option<(i64, u64, [u8; 16])>> {
    let found = tx.query_row(
        "SELECT s.seq,s.account,s.id FROM draft d JOIN submission s ON s.seq=d.submission
        WHERE d.id=? AND d.gone IS NULL",
        [draft],
        |r| Ok((r.get(0)?, u64::from_be_bytes(r.get(1)?), r.get(2)?)),
    );
    Ok(found.optional()?)
}

/// Deletes 1 MiB of what a finished or deleted draft had attached, or the draft once that is gone.
/// True if there may be more.
pub(crate) fn purge(db: &Connection) -> Result<bool> {
    db.execute(
        &format!(
            "UPDATE draft SET gone=0 WHERE gone IS NULL
            AND submission IN (SELECT seq FROM submission s WHERE {OVER})"
        ),
        [],
    )?;
    let chunk = "DELETE FROM draft_chunk WHERE rowid=(SELECT c.rowid FROM draft_chunk c
        JOIN draft_file f ON f.id=c.file JOIN draft d ON d.id=f.draft
        WHERE d.gone<=unixepoch() LIMIT 1)";
    if db.execute(chunk, [])? > 0 {
        return Ok(true);
    }
    db.execute(
        "DELETE FROM draft_file WHERE draft IN (SELECT id FROM draft WHERE gone<=unixepoch())",
        [],
    )?;
    db.execute("DELETE FROM draft WHERE gone<=unixepoch()", [])?;
    Ok(false)
}

pub(crate) fn remove(tx: &Transaction<'_>, account: [u8; 8]) -> Result<()> {
    for delete in [
        "DELETE FROM draft_chunk WHERE file IN (SELECT f.id FROM draft_file f
            JOIN draft d ON d.id=f.draft WHERE d.account=?)",
        "DELETE FROM draft_file WHERE draft IN (SELECT id FROM draft WHERE account=?)",
        "DELETE FROM draft WHERE account=?",
    ] {
        tx.execute(delete, [account])?;
    }
    Ok(())
}

impl Store {
    /// Keeps what was typed and returns the draft with its new revision. `over` is the draft and
    /// the revision that it replaces. If that was changed, sent or deleted meanwhile, this becomes
    /// a draft of its own, with the same files, so that no text is lost.
    pub fn save_draft(
        &mut self,
        over: Option<(i64, i64)>,
        draft: &Draft,
        now: u64,
    ) -> Result<(i64, i64)> {
        let lines = [&draft.to, &draft.cc, &draft.bcc, &draft.subject];
        let mut lines = lines.into_iter().chain([&draft.answers, &draft.references]);
        if draft.body.len() > MAX_BODY || lines.any(|line| line.len() > MAX_LINE) {
            return Err(Error::InvalidInput);
        }
        let tx = self.db.transaction()?;
        let current = "SELECT id FROM draft WHERE id=? AND revision=? AND submission IS NULL
            AND gone IS NULL";
        let current: Option<i64> = match over {
            Some((id, revision)) => tx
                .query_row(current, [id, revision], |r| r.get(0))
                .optional()?,
            None => None,
        };
        let kept = tx.query_row(
            "INSERT INTO draft(id,account,revision,edited,recipients,copied,hidden,subject,body,
            answers,refs) VALUES(?,?,1,?,?,?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET
            account=excluded.account,revision=revision+1,edited=excluded.edited,
            recipients=excluded.recipients,copied=excluded.copied,hidden=excluded.hidden,
            subject=excluded.subject,body=excluded.body,answers=excluded.answers,refs=excluded.refs
            RETURNING id,revision",
            params![
                current,
                draft.account.to_be_bytes(),
                seconds(now)?,
                draft.to,
                draft.cc,
                draft.bcc,
                draft.subject,
                draft.body,
                draft.answers,
                draft.references,
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if let (Some((other, _)), None) = (over, current) {
            copy_files(&tx, other, kept.0)?;
        }
        tx.commit()?;
        Ok(kept)
    }

    /// Announces a file of a draft, whose content follows with [`Self::fill`]. `None` if the draft
    /// cannot be changed any more. `InvalidInput` if there are too many files or they are too large.
    pub fn attach(&mut self, draft: i64, name: &str, kind: &str, size: u64) -> Result<Option<i64>> {
        if name.len() > MAX_LINE || kind.len() > MAX_LINE {
            return Err(Error::InvalidInput);
        }
        let tx = self.db.transaction()?;
        if !open(&tx, draft)? {
            return Ok(None);
        }
        let (count, all): (i64, i64) = tx.query_row(
            "SELECT count(*),coalesce(sum(size),0) FROM draft_file WHERE draft=?",
            [draft],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if count >= FILES || (all as u64).saturating_add(size) > MAX_FILES {
            return Err(Error::InvalidInput);
        }
        tx.execute(
            "INSERT INTO draft_file(draft,name,kind,size) VALUES(?,?,?,?)",
            params![draft, name, kind, size as i64],
        )?;
        let file = tx.last_insert_rowid();
        tx.commit()?;
        Ok(Some(file))
    }

    /// Adds content at `from`, which has to be where the last piece ended. Returns the next `from`,
    /// or `None` if the file is not there any more.
    pub fn fill(&mut self, file: i64, from: u64, content: &[u8]) -> Result<Option<u64>> {
        let tx = self.db.transaction()?;
        let found = tx.query_row(
            "SELECT draft,size,(SELECT coalesce(sum(length(data)),0) FROM draft_chunk
            WHERE file=f.id) FROM draft_file f WHERE id=?",
            [file],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, i64>(1)? as u64,
                    r.get::<_, i64>(2)? as u64,
                ))
            },
        );
        let Some((draft, size, there)) = found.optional()? else {
            return Ok(None);
        };
        if !open(&tx, draft)? {
            return Ok(None);
        }
        let next = there + content.len() as u64;
        if from != there || content.is_empty() || next > size {
            return Err(Error::Conflict);
        }
        tx.execute(
            "INSERT INTO draft_chunk VALUES(?,?,?)",
            params![file, from as i64, content],
        )?;
        tx.commit()?;
        Ok(Some(next))
    }

    /// False if the file is gone or the draft cannot be changed any more.
    pub fn detach(&mut self, file: i64) -> Result<bool> {
        let tx = self.db.transaction()?;
        let find = "SELECT draft FROM draft_file WHERE id=?";
        let draft = tx.query_row(find, [file], |r| r.get(0)).optional()?;
        if !draft.map_or(Ok(false), |draft| open(&tx, draft))? {
            return Ok(false);
        }
        tx.execute("DELETE FROM draft_chunk WHERE file=?", [file])?;
        tx.execute("DELETE FROM draft_file WHERE id=?", [file])?;
        tx.commit()?;
        Ok(true)
    }

    /// Hides a draft at once and lets the cleanup delete it from `when` on. `None` brings it back.
    /// False if it is sent, or gone for good.
    pub fn throw_away(&mut self, draft: i64, when: Option<u64>) -> Result<bool> {
        let when = when.map(seconds).transpose()?;
        let changed = self.db.execute(
            "UPDATE draft SET gone=?2 WHERE id=?1 AND submission IS NULL
            AND (gone IS NULL)=(?2 IS NOT NULL)",
            params![draft, when],
        )?;
        Ok(changed > 0)
    }

    pub fn draft(&self, draft: i64) -> Result<Option<Saved>> {
        saved(&self.db, draft)
    }

    /// The content of one of its files.
    pub fn file(&self, file: i64) -> Result<Vec<u8>> {
        let mut stmt = self
            .db
            .prepare("SELECT data FROM draft_chunk WHERE file=? ORDER BY start")?;
        let mut content = Vec::new();
        for chunk in stmt.query_map([file], |r| r.get::<_, Vec<u8>>(0))? {
            content.extend(chunk?);
        }
        Ok(content)
    }

    /// Puts the message that was made of a draft into the outbox, where it waits until `due`.
    /// `copy` asks for a copy in the Sent folder. False, and nothing is sent, if the draft is not
    /// at this revision any more.
    pub fn send_draft(
        &mut self,
        (draft, revision): (i64, i64),
        out: &Outgoing<'_>,
        copy: bool,
        due: u64,
    ) -> Result<bool> {
        let tx = self.db.transaction()?;
        let account = tx.query_row(
            "SELECT account FROM draft WHERE id=? AND revision=? AND submission IS NULL
            AND gone IS NULL",
            [draft, revision],
            |r| Ok(u64::from_be_bytes(r.get(0)?)),
        );
        let Some(account) = account.optional()? else {
            return Ok(false);
        };
        let seq = outbox::queue(&tx, account, out, due)?;
        if copy {
            tx.execute("UPDATE submission SET copy='wanted' WHERE seq=?", [seq])?;
        }
        let link = "UPDATE draft SET submission=? WHERE id=?";
        tx.execute(link, [seq, draft])?;
        tx.commit()?;
        Ok(true)
    }

    /// Makes a sent draft a draft again and calls off whatever did not leave. `without` takes the
    /// addresses that accepted the message out of an address line, so that they do not get it
    /// twice. False while it is being sent, while it is unknown whether somebody has it, or once
    /// everybody has it.
    pub fn reopen(
        &mut self,
        draft: i64,
        without: impl Fn(&str, &[String]) -> String,
    ) -> Result<bool> {
        let tx = self.db.transaction()?;
        let Some((seq, ..)) = sent(&tx, draft)? else {
            return Ok(false);
        };
        let too_late: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM submission_recipient WHERE submission=?1
            AND (sending=1 OR state='unknown')) OR NOT EXISTS(SELECT 1 FROM submission_recipient
            WHERE submission=?1 AND state!='accepted')",
            [seq],
            |r| r.get(0),
        )?;
        if too_late {
            return Ok(false);
        }
        let accepted: Vec<String> = tx
            .prepare(
                "SELECT address FROM submission_recipient WHERE submission=? AND state='accepted'",
            )?
            .query_map([seq], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        tx.execute(
            "UPDATE submission_recipient SET state='canceled' WHERE submission=?
            AND state!='accepted'",
            [seq],
        )?;
        tx.execute(
            "UPDATE draft SET submission=NULL,revision=revision+1 WHERE id=?",
            [draft],
        )?;
        if !accepted.is_empty() {
            for line in ["recipients", "copied", "hidden"] {
                let find = format!("SELECT {line} FROM draft WHERE id=?");
                let typed: String = tx.query_row(&find, [draft], |r| r.get(0))?;
                let update = format!("UPDATE draft SET {line}=? WHERE id=?");
                tx.execute(&update, params![without(&typed, &accepted), draft])?;
            }
        }
        tx.commit()?;
        Ok(true)
    }

    /// Applies a decision to all recipients of a sent draft that it fits. To cancel also gives up
    /// the copy in the Sent folder, if that failed. False if there was nothing to decide.
    pub fn decide(&mut self, draft: i64, resolution: Resolution, now: u64) -> Result<bool> {
        let fitting = match resolution {
            Resolution::MarkSent => "state='unknown'",
            Resolution::Cancel => "state NOT IN ('accepted','canceled')",
            Resolution::SendAgain => "state IN ('deferred','unknown')",
        };
        let tx = self.db.transaction()?;
        let Some((seq, account, id)) = sent(&tx, draft)? else {
            return Ok(false);
        };
        let addresses: Vec<String> = tx
            .prepare(&format!(
                "SELECT address FROM submission_recipient WHERE submission=? AND sending=0
                AND {fitting}"
            ))?
            .query_map([seq], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let list: Vec<&str> = addresses.iter().map(String::as_str).collect();
        outbox::resolve(&tx, account, id, &list, resolution, now)?;
        let mut done = !list.is_empty();
        if matches!(resolution, Resolution::Cancel) {
            let forget = "UPDATE submission SET copy='none' WHERE seq=? AND copy='failed'";
            done |= tx.execute(forget, [seq])? > 0;
        }
        tx.commit()?;
        Ok(done)
    }
}

/// Gives a draft the files of another one.
fn copy_files(tx: &Transaction<'_>, from: i64, to: i64) -> Result<()> {
    for DraftFile { id, .. } in files(tx, from)? {
        tx.execute(
            "INSERT INTO draft_file(draft,name,kind,size) SELECT ?,name,kind,size FROM draft_file
            WHERE id=?",
            [to, id],
        )?;
        tx.execute(
            "INSERT INTO draft_chunk SELECT ?,start,data FROM draft_chunk WHERE file=?",
            [tx.last_insert_rowid(), id],
        )?;
    }
    Ok(())
}

impl Reader {
    /// The drafts that were not sent, last edited first.
    pub fn drafts(&self) -> Result<Vec<Heading>> {
        let mut stmt = self.db.prepare(&format!(
            "SELECT {HEADING} FROM draft d WHERE submission IS NULL AND gone IS NULL
            ORDER BY edited DESC,id DESC"
        ))?;
        let drafts = stmt.query_map([], heading)?;
        Ok(drafts.collect::<rusqlite::Result<_>>()?)
    }

    pub fn draft(&self, draft: i64) -> Result<Option<Saved>> {
        // The files have to belong to this revision.
        let tx = self.db.unchecked_transaction()?;
        saved(&tx, draft)
    }

    /// The sent drafts that are not done, oldest first.
    pub fn departing(&self) -> Result<Vec<Departing>> {
        let tx = self.db.unchecked_transaction()?;
        let mut stmt = tx.prepare(&format!(
            "SELECT {HEADING},s.seq,s.copy='failed' FROM draft d JOIN submission s
            ON s.seq=d.submission WHERE d.gone IS NULL AND NOT ({OVER}) ORDER BY s.seq"
        ))?;
        let mut recipients = tx.prepare(&format!(
            "SELECT {} FROM submission_recipient r WHERE submission=? ORDER BY address",
            outbox::RECIPIENT
        ))?;
        let departing = stmt.query_map([], |r| {
            let recipients =
                recipients.query_map([r.get::<_, i64>(5)?], |r| outbox::recipient(r, 0))?;
            Ok(Departing {
                heading: heading(r)?,
                recipients: recipients.collect::<rusqlite::Result<_>>()?,
                uncopied: r.get(6)?,
            })
        })?;
        Ok(departing.collect::<rusqlite::Result<_>>()?)
    }
}

impl Departing {
    /// Whether it can still be taken back without anybody having it.
    pub fn untouched(&self) -> bool {
        let waits = |r: &RecipientStatus| r.state == RecipientState::Queued && r.attempts == 0;
        self.recipients.iter().all(waits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Account, Ended, Error, Filed, Reply, Server, Servers};
    use RecipientState::*;
    use zeroize::Zeroizing;

    const PASS: &str = "synthetic draft test";

    fn open() -> (tempfile::TempDir, Store, Reader) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        Store::create(&dir, PASS).unwrap();
        let (store, reader) = Store::unlock_for_reading(&dir, PASS).unwrap();
        (tmp, store, reader)
    }

    fn typed(to: &str) -> Draft {
        Draft {
            account: 7,
            to: to.into(),
            subject: "Größe".into(),
            body: "line\n".into(),
            ..Draft::default()
        }
    }

    fn send(store: &mut Store, draft: (i64, i64), to: &[&str], copy: bool, due: u64) -> bool {
        let out = Outgoing {
            id: [draft.1 as u8; 16],
            sender: "me@example.test",
            recipients: to,
            message: b"synthetic message",
        };
        store.send_draft(draft, &out, copy, due).unwrap()
    }

    fn reply(code: u16) -> Reply {
        Reply {
            code,
            enhanced: None,
        }
    }

    /// One attempt in which the server answers each recipient like this.
    fn attempt(store: &mut Store, now: u64, codes: &[u16], ended: Ended<'_>) {
        let attempt = store.claim_submission(7, now).unwrap().unwrap();
        let to = attempt.recipients.iter().map(String::as_str);
        let replies: Vec<_> = to.zip(codes.iter().map(|code| reply(*code))).collect();
        store.begin_content(&attempt, &replies, now).unwrap();
        store.end_attempt(&attempt, ended, now).unwrap();
    }

    fn states(reader: &Reader) -> Vec<RecipientState> {
        let departing = reader.departing().unwrap();
        let all = departing.iter().flat_map(|mail| &mail.recipients);
        all.map(|recipient| recipient.state).collect()
    }

    fn rows(store: &Store, table: &str) -> i64 {
        let count = format!("SELECT count(*) FROM {table}");
        store.db.query_row(&count, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn two_windows_never_overwrite_each_other() {
        let (_tmp, mut store, reader) = open();
        let first = store.save_draft(None, &typed("a"), 5).unwrap();
        let file = store
            .attach(first.0, "f", "text/plain", 3)
            .unwrap()
            .unwrap();
        assert_eq!(store.fill(file, 0, b"abc"), Ok(Some(3)));
        let second = store.save_draft(Some(first), &typed("b"), 6).unwrap();
        assert_eq!(second, (first.0, 2));
        // The other window still has the first revision.
        let other = store.save_draft(Some(first), &typed("c"), 7).unwrap();
        assert_ne!(other.0, first.0);
        let to = |id| store.draft(id).unwrap().unwrap().draft.to;
        assert_eq!((to(first.0), to(other.0)), ("b".into(), "c".into()));
        let copied = &store.draft(other.0).unwrap().unwrap().files[0];
        assert!(copied.whole && copied.id != file);
        assert_eq!(store.file(copied.id).unwrap(), b"abc");
        let list = reader.drafts().unwrap();
        assert_eq!(list.iter().map(|d| d.edited).collect::<Vec<_>>(), [7, 6]);

        // One that was sent or deleted is not changed either.
        assert!(send(&mut store, second, &["b"], false, 9));
        let late = store.save_draft(Some(second), &typed("d"), 8).unwrap();
        assert!(late.0 != first.0 && late.1 == 1);
        assert_eq!(store.throw_away(late.0, Some(1 << 40)), Ok(true));
        assert_eq!(store.throw_away(late.0, Some(1 << 40)), Ok(false));
        assert_eq!(store.draft(late.0), Ok(None));
        assert_eq!(store.throw_away(late.0, None), Ok(true));
        assert_eq!(store.draft(late.0).unwrap().unwrap().draft.to, "d");
        let large = Draft {
            body: "x".repeat(MAX_BODY + 1),
            ..typed("a")
        };
        assert_eq!(store.save_draft(None, &large, 9), Err(Error::InvalidInput));
    }

    #[test]
    fn files_arrive_in_order_and_within_the_limit() {
        let (_tmp, mut store, _reader) = open();
        let draft = store.save_draft(None, &typed("a"), 5).unwrap();
        let mut attach = |size| store.attach(draft.0, "f", "text/plain", size);
        let file = attach(5).unwrap().unwrap();
        assert_eq!(attach(MAX_FILES - 4), Err(Error::InvalidInput));
        assert_eq!(attach(u64::MAX), Err(Error::InvalidInput));
        let empty = attach(0).unwrap().unwrap();
        assert_eq!(store.fill(file, 0, b"abc"), Ok(Some(3)));
        for (from, content) in [(0, &b"x"[..]), (4, b"x"), (3, b"xyz"), (3, b"")] {
            assert_eq!(store.fill(file, from, content), Err(Error::Conflict));
        }
        let whole = |store: &Store| -> Vec<bool> {
            let files = store.draft(draft.0).unwrap().unwrap().files;
            files.iter().map(|file| file.whole).collect()
        };
        assert_eq!(whole(&store), [false, true]);
        assert_eq!(store.fill(file, 3, b"de"), Ok(Some(5)));
        assert_eq!(whole(&store), [true, true]);
        assert_eq!(store.file(file).unwrap(), b"abcde");
        assert_eq!(store.detach(file), Ok(true));
        assert_eq!(store.detach(file), Ok(false));
        assert_eq!(store.fill(file, 5, b"x"), Ok(None));

        // What was sent stays as it was sent.
        assert!(send(&mut store, draft, &["a"], false, 9));
        assert_eq!(store.attach(draft.0, "f", "text/plain", 1), Ok(None));
        assert_eq!(store.fill(empty, 0, b"x"), Ok(None));
        assert_eq!(store.detach(empty), Ok(false));
    }

    #[test]
    fn a_mail_can_be_taken_back_until_it_leaves() {
        let (_tmp, mut store, reader) = open();
        let draft = store.save_draft(None, &typed("a, b"), 5).unwrap();
        assert!(!send(&mut store, (draft.0, 2), &["a"], false, 15));
        assert!(send(&mut store, draft, &["a", "b"], false, 15));
        // A second click sends nothing more.
        assert!(!send(&mut store, draft, &["a", "b"], false, 15));
        assert!(reader.drafts().unwrap().is_empty());
        assert!(reader.departing().unwrap()[0].untouched());
        assert!(store.claim_submission(7, 14).unwrap().is_none());

        let keep = |line: &str, _: &[String]| panic!("nobody has it: {line}");
        assert_eq!(store.reopen(draft.0, keep), Ok(true));
        assert_eq!(store.reopen(draft.0, keep), Ok(false));
        assert!(store.claim_submission(7, 1 << 40).unwrap().is_none());
        assert!(reader.departing().unwrap().is_empty());
        let again = store.draft(draft.0).unwrap().unwrap();
        assert_eq!((again.revision, &*again.draft.to), (2, "a, b"));

        // Not while it leaves, and not while it is unclear who has it.
        assert!(send(&mut store, (draft.0, 2), &["a", "b"], false, 15));
        let leaving = store.claim_submission(7, 15).unwrap().unwrap();
        assert_eq!(store.reopen(draft.0, keep), Ok(false));
        assert!(!reader.departing().unwrap()[0].untouched());
        let replies = [("a", reply(250)), ("b", reply(250))];
        store.begin_content(&leaving, &replies, 20).unwrap();
        store.end_attempt(&leaving, Ended::Unknown, 20).unwrap();
        assert_eq!(store.reopen(draft.0, keep), Ok(false));
        assert_eq!(states(&reader), [Unknown, Unknown]);
        assert_eq!(store.decide(draft.0, Resolution::MarkSent, 21), Ok(true));
        assert!(reader.departing().unwrap().is_empty());
    }

    #[test]
    fn a_refused_mail_is_corrected_without_a_second_copy_for_the_others() {
        let (_tmp, mut store, reader) = open();
        let draft = store.save_draft(None, &typed("a, b, c"), 5).unwrap();
        assert!(send(&mut store, draft, &["a", "b", "c"], false, 5));
        attempt(&mut store, 5, &[250, 550, 450], Ended::Final(reply(250)));
        assert_eq!(states(&reader), [Accepted, Refused, Deferred]);
        assert_eq!(store.decide(draft.0, Resolution::MarkSent, 6), Ok(false));
        let without = |line: &str, accepted: &[String]| {
            assert_eq!(accepted, ["a"]);
            line.replace("a, ", "")
        };
        assert_eq!(store.reopen(draft.0, without), Ok(true));
        assert_eq!(store.draft(draft.0).unwrap().unwrap().draft.to, "b, c");
        assert!(store.claim_submission(7, 1 << 40).unwrap().is_none());

        // Or it is given up, and then the draft goes with everything in it.
        let file = store
            .attach(draft.0, "f", "text/plain", 2)
            .unwrap()
            .unwrap();
        store.fill(file, 0, b"ab").unwrap();
        assert!(send(&mut store, (draft.0, 2), &["b", "c"], false, 7));
        let leaving = store.claim_submission(7, 7).unwrap().unwrap();
        let refused = [("b", reply(550)), ("c", reply(550))];
        store
            .end_attempt(&leaving, Ended::NotSent(&refused), 9)
            .unwrap();
        assert_eq!(states(&reader), [Refused, Refused]);
        assert_eq!(store.decide(draft.0, Resolution::Cancel, 9), Ok(true));
        assert!(reader.departing().unwrap().is_empty());
        while store.clean(10).unwrap() {}
        assert_eq!(rows(&store, "draft") + rows(&store, "draft_chunk"), 0);
    }

    #[test]
    fn a_finished_mail_takes_its_draft_along() {
        let (_tmp, mut store, reader) = open();
        for (n, to) in ["done", "given up", "waits"].into_iter().enumerate() {
            let (id, _) = store.save_draft(None, &typed(to), 5).unwrap();
            let file = store.attach(id, "f", "text/plain", 2).unwrap().unwrap();
            store.fill(file, 0, b"a").unwrap();
            store.fill(file, 1, b"b").unwrap();
            // The id of the message comes from the revision.
            let mut draft = (id, 1);
            for _ in 0..n {
                draft = store.save_draft(Some(draft), &typed(to), 5).unwrap();
            }
            assert!(send(&mut store, draft, &["x"], false, 5));
        }
        attempt(&mut store, 5, &[250], Ended::Final(reply(250)));
        attempt(&mut store, 5, &[250], Ended::Final(reply(550)));
        assert_eq!(states(&reader), [Refused, Queued]);
        assert_eq!(store.decide(2, Resolution::Cancel, 6), Ok(true));
        assert_eq!(states(&reader), [Queued]);
        while store.clean(10).unwrap() {}
        let tables = ["draft", "draft_file", "draft_chunk", "submission_chunk"];
        assert_eq!(tables.map(|table| rows(&store, table)), [1, 1, 2, 1]);
        assert_eq!(store.draft(3).unwrap().unwrap().draft.to, "waits");
    }

    #[test]
    fn the_sent_copy_is_tried_three_times_and_keeps_the_message() {
        let (_tmp, mut store, reader) = open();
        for n in 1..=3 {
            let mut draft = store.save_draft(None, &typed("a"), 5).unwrap();
            for _ in 1..n {
                draft = store.save_draft(Some(draft), &typed("a"), 5).unwrap();
            }
            assert!(send(&mut store, draft, &["a", "b"], true, 5));
        }
        // Nothing to file while nobody has it.
        assert!(store.claim_copy(7).unwrap().is_none());
        attempt(&mut store, 5, &[250, 250], Ended::Final(reply(250)));
        while store.clean(10).unwrap() {}
        assert!(store.claim_copy(8).unwrap().is_none(), "another account");
        let copy = store.claim_copy(7).unwrap().unwrap();
        assert_eq!((copy.tries, &*copy.message), (1, &b"synthetic message"[..]));
        store.end_copy(&copy, Filed::NotYet).unwrap();
        assert_eq!(states(&reader).len(), 6);
        let copy = store.claim_copy(7).unwrap().unwrap();
        assert_eq!(copy.tries, 2);
        store.end_copy(&copy, Filed::Yes).unwrap();
        assert!(store.claim_copy(7).unwrap().is_none());
        assert_eq!(states(&reader).len(), 4);

        // Given up after the third try, also if that one ended in a crash.
        attempt(&mut store, 5, &[250, 250], Ended::Final(reply(250)));
        for _ in 0..3 {
            store.claim_copy(7).unwrap().unwrap();
        }
        assert!(store.claim_copy(7).unwrap().is_none());
        outbox::recover(&store.db).unwrap();
        assert!(reader.departing().unwrap()[0].uncopied);
        // Everybody has it, so there is nobody left to send it to.
        let same = |line: &str, _: &[String]| line.to_owned();
        assert_eq!(store.reopen(2, same), Ok(false));
        assert_eq!(store.decide(2, Resolution::Cancel, 6), Ok(true));
        assert_eq!(states(&reader), [Queued, Queued]);

        // One that nobody accepted has no copy.
        assert_eq!(store.decide(3, Resolution::Cancel, 6), Ok(true));
        assert!(store.claim_copy(7).unwrap().is_none());
        while store.clean(10).unwrap() {}
        assert_eq!(rows(&store, "submission_chunk") + rows(&store, "draft"), 0);
    }

    #[test]
    fn accounts_have_a_name_and_know_who_files_the_copy() {
        let (_tmp, mut store, reader) = open();
        let server = |host: &str| Server {
            host: host.into(),
            port: 465,
            starttls: false,
            user: "u".into(),
        };
        let both = |smtp| Servers::Imap {
            imap: server("imap.example.test"),
            smtp: server(smtp),
        };
        let kinds = [
            (both("smtp.gmail.com"), Some(false)),
            (both("SMTP.Office365.com"), Some(false)),
            (both("smtp.notgmail.com"), Some(true)),
            (Servers::Smtp(server("smtp.example.test")), None),
            (Servers::Jmap(server("jmap.example.test")), None),
        ];
        for (n, (servers, copies)) in kinds.into_iter().enumerate() {
            let account = Account {
                address: format!("{n}@example.test"),
                secret: Zeroizing::new("synthetic".into()),
                token: false,
                servers,
            };
            store.add_account(&account).unwrap();
            assert_eq!(reader.senders().unwrap()[n].copies, copies, "{n}");
        }
        assert_eq!(store.set_sender(3, Some("Zoë"), None), Ok(true));
        assert_eq!(store.set_sender(3, None, Some(true)), Ok(true));
        assert_eq!(store.set_sender(99, Some("Zoë"), None), Ok(false));
        let bad = store.set_sender(3, Some("a\r\nBcc: x"), None);
        assert_eq!(bad, Err(Error::InvalidInput));
        let first = store.senders().unwrap().remove(0);
        assert_eq!((&*first.name, first.copies), ("Zoë", Some(true)));

        // Its drafts go with it, but not those of others.
        for account in [3, 4] {
            let draft = Draft {
                account,
                ..typed("a")
            };
            let (id, _) = store.save_draft(None, &draft, 1).unwrap();
            let file = store.attach(id, "f", "text/plain", 1).unwrap().unwrap();
            store.fill(file, 0, b"x").unwrap();
        }
        assert_eq!(store.remove_account("0@example.test"), Ok(true));
        let tables = ["draft", "draft_file", "draft_chunk"];
        assert_eq!(tables.map(|table| rows(&store, table)), [1, 1, 1]);
    }
}
