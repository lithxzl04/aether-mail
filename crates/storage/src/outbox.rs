//! Outgoing mail queue (backlog F, ADR-0007). Nothing reaches the wire before the state it
//! would change is durable. See .agents/design/submission.md.
use crate::{Error, Result, Store};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

/// Largest frozen message. A server's SIZE limit can only lower it.
pub const MAX_MESSAGE: usize = 50 << 20;
/// Automatic attempts per recipient. After that the user decides.
pub const MAX_ATTEMPTS: u32 = 8;
/// RFC 5321 §4.5.3.1.8 requires servers to accept at least 100 recipients per transaction.
const ATTEMPT_RECIPIENTS: i64 = 100;
// shortcut: an arbitrary bound on recipients per message. Revisit with real usage.
const MAX_RECIPIENTS: usize = 1000;
const CHUNK: usize = 1 << 20;
/// How often filing the copy in the Sent folder is tried.
const MAX_COPIES: u32 = 3;

pub struct Outgoing<'a> {
    /// Chosen by the caller, so a repeated Send queues one message.
    pub id: [u8; 16],
    pub sender: &'a str,
    /// Envelope recipients, Bcc included.
    pub recipients: &'a [&'a str],
    /// Frozen MIME with Message-ID and Date, and without a Bcc header.
    pub message: &'a [u8],
}

/// A server reply: the basic code and, if given, the RFC 3463 enhanced status code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply {
    pub code: u16,
    pub enhanced: Option<(u8, u16, u16)>,
}

pub enum Ended<'a> {
    /// The final reply to the content.
    Final(Reply),
    /// The content may have reached the server, but its final reply was lost.
    Unknown,
    /// No content was sent. A listed 5xx refuses its recipient. Every other recipient of the
    /// attempt is deferred.
    NotSent(&'a [(&'a str, Reply)]),
}

/// A message whose copy goes into the Sent folder.
pub struct Filing {
    seq: i64,
    /// This one included. From the second on, the copy may be there already.
    pub tries: u32,
    pub message: Vec<u8>,
}

/// Whether the copy is in the Sent folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filed {
    Yes,
    /// It failed or is unclear.
    NotYet,
    /// Another try would not help.
    Never,
}

/// A user decision about recipients that are not in an attempt.
#[derive(Clone, Copy)]
pub enum Resolution {
    /// From queued, deferred or unknown.
    MarkSent,
    /// From queued, deferred, unknown or refused.
    Cancel,
    /// From deferred or unknown. Resets the attempt count. The message may arrive twice.
    SendAgain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecipientState {
    Queued,
    Accepted,
    Refused,
    Deferred,
    Unknown,
    Canceled,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RecipientStatus {
    pub address: String,
    pub state: RecipientState,
    pub attempts: u32,
    pub due: u64,
    /// Held by the current attempt.
    pub sending: bool,
    pub code: Option<u16>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Submission {
    pub id: [u8; 16],
    pub recipients: Vec<RecipientStatus>,
}

/// One claimed attempt. Report it with `begin_content` and then `end_attempt`.
pub struct Attempt {
    pub account: u64,
    seq: i64,
    number: i64,
    pub sender: String,
    /// The recipients this attempt sends to, in address order.
    pub recipients: Vec<String>,
    pub message: Vec<u8>,
    /// Attempts so far, this one included. The highest count among its recipients.
    pub tries: u32,
}

pub(crate) fn valid_address(address: &str) -> bool {
    // Control characters could inject SMTP commands. Angle brackets would break the path.
    !address.is_empty()
        && address.len() <= 320
        && !address
            .chars()
            .any(|c| c.is_control() || c == '<' || c == '>')
}

fn class(reply: Reply) -> Result<u16> {
    let class = reply.code / 100;
    let enhanced = reply
        .enhanced
        .is_none_or(|(c, s, d)| matches!(c, 2 | 4 | 5) && s <= 999 && d <= 999);
    if !(200..600).contains(&reply.code) || class == 3 || !enhanced {
        return Err(Error::InvalidInput);
    }
    Ok(class)
}

fn enhanced(reply: Reply) -> Option<String> {
    reply.enhanced.map(|(c, s, d)| format!("{c}.{s}.{d}"))
}

pub(crate) fn seconds(time: u64) -> Result<i64> {
    i64::try_from(time).map_err(|_| Error::InvalidInput)
}

/// The columns of a `submission_recipient r` that [`recipient`] reads.
pub(crate) const RECIPIENT: &str = "r.address,r.state,r.attempts,r.due,r.sending,r.code";

pub(crate) fn recipient(r: &Row<'_>, first: usize) -> rusqlite::Result<RecipientStatus> {
    let state = match r.get::<_, String>(first + 1)?.as_str() {
        "queued" => RecipientState::Queued,
        "accepted" => RecipientState::Accepted,
        "refused" => RecipientState::Refused,
        "deferred" => RecipientState::Deferred,
        "unknown" => RecipientState::Unknown,
        "canceled" => RecipientState::Canceled,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    let due = u64::try_from(r.get::<_, i64>(first + 3)?);
    Ok(RecipientStatus {
        address: r.get(first)?,
        state,
        attempts: r.get(first + 2)?,
        due: due.map_err(|_| rusqlite::Error::InvalidQuery)?,
        sending: r.get(first + 4)?,
        code: r.get(first + 5)?,
    })
}

fn message(tx: &Connection, seq: i64) -> Result<Vec<u8>> {
    let mut stmt =
        tx.prepare("SELECT data FROM submission_chunk WHERE submission=? ORDER BY ordinal")?;
    let chunks = stmt.query_map([seq], |r| r.get::<_, Vec<u8>>(0))?;
    let mut bytes = Vec::new();
    for chunk in chunks {
        bytes.extend(chunk?);
    }
    Ok(bytes)
}

fn current(tx: &Transaction, attempt: &Attempt, phase: &str) -> Result<()> {
    let current: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM submission WHERE seq=? AND account=? AND attempt=? AND phase=?)",
        params![attempt.seq, attempt.account.to_be_bytes(), attempt.number, phase],
        |r| r.get(0),
    )?;
    if current {
        Ok(())
    } else {
        Err(Error::Conflict)
    }
}

/// Delete one chunk of a message that no recipient can need again. True if there was one.
/// Separate from the commit of an outcome, which must not wait for 50 MiB to be deleted.
pub(crate) fn purge(db: &Connection) -> Result<bool> {
    let deleted = db.execute(
        "DELETE FROM submission_chunk WHERE rowid=(SELECT c.rowid FROM submission_chunk c
            WHERE NOT EXISTS(SELECT 1 FROM submission_recipient WHERE submission=c.submission
            AND state IN ('queued','deferred','unknown')) AND NOT EXISTS(SELECT 1 FROM submission s
            WHERE seq=c.submission AND copy='wanted' AND EXISTS(SELECT 1 FROM submission_recipient
            WHERE submission=s.seq AND state='accepted')) LIMIT 1)",
        [],
    )?;
    Ok(deleted > 0)
}

/// Settle attempts a crash or lock interrupted. Content may have left during `sending`.
/// Interrupted attempts count towards the bound, so a recipient that reached it is deferred.
/// Otherwise it would stay queued, never be claimed, and refuse `SendAgain`.
pub(crate) fn recover(db: &Connection) -> Result<()> {
    db.execute_batch(&format!(
        "BEGIN IMMEDIATE;
        UPDATE submission_recipient SET state='unknown', sending=0 WHERE sending=1
            AND submission IN (SELECT seq FROM submission WHERE phase='sending');
        UPDATE submission_recipient SET sending=0 WHERE sending=1;
        UPDATE submission_recipient SET state='deferred'
            WHERE state='queued' AND attempts>={MAX_ATTEMPTS};
        UPDATE submission SET phase='idle' WHERE phase!='idle';
        UPDATE submission SET copy='failed' WHERE copy='wanted' AND copy_tries>={MAX_COPIES};
        COMMIT;"
    ))?;
    Ok(())
}

/// Puts a message into the outbox, or finds the same one there. See [`Store::queue`].
pub(crate) fn queue(
    tx: &Transaction<'_>,
    account: u64,
    out: &Outgoing<'_>,
    now: u64,
) -> Result<i64> {
    let mut recipients = out.recipients.to_vec();
    recipients.sort_unstable();
    let distinct = recipients.windows(2).all(|pair| pair[0] != pair[1]);
    if out.message.is_empty()
        || out.message.len() > MAX_MESSAGE
        || recipients.is_empty()
        || recipients.len() > MAX_RECIPIENTS
        || !distinct
        || !valid_address(out.sender)
        || !recipients.iter().all(|r| valid_address(r))
    {
        return Err(Error::InvalidInput);
    }
    let now = seconds(now)?;
    let key = account.to_be_bytes();
    let existing: Option<(i64, String)> = tx
        .query_row(
            "SELECT seq,sender FROM submission WHERE account=? AND id=?",
            params![key, out.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((seq, sender)) = existing {
        let stored = message(tx, seq)?;
        let listed: Vec<String> = tx
            .prepare(
                "SELECT address FROM submission_recipient WHERE submission=? ORDER BY address",
            )?
            .query_map([seq], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let same = sender == out.sender && stored == out.message && listed == recipients;
        let open: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM submission_recipient WHERE submission=?
            AND state IN ('queued','deferred','unknown'))",
            [seq],
            |r| r.get(0),
        )?;
        return if !open || same {
            Ok(seq)
        } else {
            Err(Error::Conflict)
        };
    }
    tx.execute(
        "INSERT INTO submission(account,id,sender,phase,attempt) VALUES(?,?,?,'idle',0)",
        params![key, out.id, out.sender],
    )?;
    let seq = tx.last_insert_rowid();
    for (ordinal, chunk) in out.message.chunks(CHUNK).enumerate() {
        tx.execute(
            "INSERT INTO submission_chunk VALUES(?,?,?)",
            params![seq, ordinal as i64, chunk],
        )?;
    }
    for address in recipients {
        tx.execute(
            "INSERT INTO submission_recipient(submission,address,state,attempts,due,sending)
            VALUES(?,?,'queued',0,?,0)",
            params![seq, address, now],
        )?;
    }
    Ok(seq)
}

/// See [`Store::resolve_recipients`].
pub(crate) fn resolve(
    tx: &Transaction<'_>,
    account: u64,
    id: [u8; 16],
    addresses: &[&str],
    resolution: Resolution,
    now: u64,
) -> Result<()> {
    let now = seconds(now)?;
    let sql = match resolution {
        Resolution::MarkSent => {
            "UPDATE submission_recipient SET state='accepted' WHERE submission=?1 AND address=?2
            AND sending=0 AND state IN ('queued','deferred','unknown') AND ?3=?3"
        }
        Resolution::Cancel => {
            "UPDATE submission_recipient SET state='canceled' WHERE submission=?1 AND address=?2
            AND sending=0 AND state IN ('queued','deferred','unknown','refused') AND ?3=?3"
        }
        Resolution::SendAgain => {
            "UPDATE submission_recipient SET state='queued', attempts=0, due=?3
            WHERE submission=?1 AND address=?2 AND sending=0 AND state IN ('deferred','unknown')"
        }
    };
    let seq: i64 = tx
        .query_row(
            "SELECT seq FROM submission WHERE account=? AND id=?",
            params![account.to_be_bytes(), id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Error::Conflict)?;
    for address in addresses {
        if tx.execute(sql, params![seq, address, now])? != 1 {
            return Err(Error::Conflict);
        }
    }
    Ok(())
}

impl Store {
    /// Persist a message before telling the user it is queued. The same ID with the same
    /// content is a no-op, and different content is a conflict. Once every recipient is
    /// final, a repeated ID is a no-op. Nothing is sent before `due`.
    pub fn queue(&mut self, account: u64, out: &Outgoing<'_>, due: u64) -> Result<()> {
        let tx = self.db.transaction()?;
        queue(&tx, account, out, due)?;
        Ok(tx.commit()?)
    }

    /// Start an attempt for the oldest message with recipients due now. One attempt runs
    /// per account at a time. Counts the attempt for each recipient before returning it.
    pub fn claim_submission(&mut self, account: u64, now: u64) -> Result<Option<Attempt>> {
        let now = seconds(now)?;
        let key = account.to_be_bytes();
        let tx = self.db.transaction()?;
        let busy: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM submission WHERE account=? AND phase!='idle')",
            [key],
            |r| r.get(0),
        )?;
        let due = "state IN ('queued','deferred') AND sending=0 AND due<=?2 AND attempts<?3";
        let next: Option<(i64, String)> = if busy {
            None
        } else {
            tx.query_row(
                &format!(
                    "SELECT seq,sender FROM submission s WHERE account=?1 AND EXISTS(
                    SELECT 1 FROM submission_recipient WHERE submission=s.seq AND {due})
                    ORDER BY seq LIMIT 1"
                ),
                params![key, now, MAX_ATTEMPTS],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
        };
        let Some((seq, sender)) = next else {
            return Ok(None);
        };
        let number: i64 = tx.query_row(
            "UPDATE submission SET phase='prepared', attempt=attempt+1 WHERE seq=? RETURNING attempt",
            [seq],
            |r| r.get(0),
        )?;
        let mut claimed: Vec<(String, u32)> = tx
            .prepare(&format!(
                "UPDATE submission_recipient SET sending=1, attempts=attempts+1
                WHERE submission=?1 AND address IN (SELECT address FROM submission_recipient
                WHERE submission=?1 AND {due} ORDER BY address LIMIT ?4) RETURNING address,attempts"
            ))?
            .query_map(params![seq, now, MAX_ATTEMPTS, ATTEMPT_RECIPIENTS], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        claimed.sort_unstable();
        let tries = claimed.iter().map(|(_, tries)| *tries).max().unwrap_or(0);
        let recipients = claimed.into_iter().map(|(address, _)| address).collect();
        let message = message(&tx, seq)?;
        tx.commit()?;
        Ok(Some(Attempt {
            account,
            seq,
            number,
            sender,
            recipients,
            message,
            tries,
        }))
    }

    /// Shortens every wait that is longer than any that was asked for, because then the clock was
    /// set back since. The limits are in seconds: `hold` for what was never tried, so that it can
    /// still be taken back, and `retry` for the rest.
    pub fn limit_waits(&mut self, account: u64, now: u64, hold: u64, retry: u64) -> Result<()> {
        self.db.execute(
            "UPDATE submission_recipient SET due=?2+iif(attempts=0,?3,?4)
            WHERE sending=0 AND state IN ('queued','deferred') AND due>?2+iif(attempts=0,?3,?4)
            AND submission IN (SELECT seq FROM submission WHERE account=?1)",
            params![
                account.to_be_bytes(),
                seconds(now)?,
                seconds(hold)?,
                seconds(retry)?
            ],
        )?;
        Ok(())
    }

    /// When the next message is due that [`Self::claim_submission`] would not give out yet.
    pub fn next_submission(&self, account: u64) -> Result<Option<u64>> {
        let due: Option<i64> = self.db.query_row(
            "SELECT min(due) FROM submission_recipient r JOIN submission s ON s.seq=r.submission
            WHERE s.account=? AND state IN ('queued','deferred') AND sending=0 AND attempts<?",
            params![account.to_be_bytes(), MAX_ATTEMPTS],
            |r| r.get(0),
        )?;
        Ok(due.map(|due| due as u64))
    }

    /// After the server's 354 to DATA: record every recipient's RCPT reply. Send content only
    /// after this returns Ok. From here on, a crash or lock leaves accepted recipients unknown.
    /// At least one reply must be 2xx, otherwise end the attempt with `Ended::NotSent`.
    pub fn begin_content(
        &mut self,
        attempt: &Attempt,
        replies: &[(&str, Reply)],
        retry_at: u64,
    ) -> Result<()> {
        let retry_at = seconds(retry_at)?;
        let mut listed: Vec<&str> = replies.iter().map(|(address, _)| *address).collect();
        listed.sort_unstable();
        let classes = replies
            .iter()
            .map(|(_, r)| class(*r))
            .collect::<Result<Vec<_>>>()?;
        if listed != attempt.recipients || !classes.contains(&2) {
            return Err(Error::InvalidInput);
        }
        let tx = self.db.transaction()?;
        current(&tx, attempt, "prepared")?;
        for ((address, reply), class) in replies.iter().zip(classes) {
            let state = match class {
                2 => "queued",
                4 => "deferred",
                _ => "refused",
            };
            let updated = tx.execute(
                "UPDATE submission_recipient SET state=CASE WHEN ?3='queued' THEN state ELSE ?3 END,
                due=CASE WHEN ?3='deferred' THEN ?4 ELSE due END, sending=(?3='queued'),
                code=?5, enhanced=?6 WHERE submission=?1 AND address=?2 AND sending=1",
                params![attempt.seq, address, state, retry_at, reply.code, enhanced(*reply)],
            )?;
            if updated != 1 {
                return Err(Error::InvalidInput);
            }
        }
        tx.execute(
            "UPDATE submission SET phase='sending' WHERE seq=?",
            [attempt.seq],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Finish an attempt. `Final` and `Unknown` follow `begin_content`, and `NotSent` replaces it.
    pub fn end_attempt(
        &mut self,
        attempt: &Attempt,
        ended: Ended<'_>,
        retry_at: u64,
    ) -> Result<()> {
        let retry_at = seconds(retry_at)?;
        let tx = self.db.transaction()?;
        let settle = "UPDATE submission_recipient SET state=?2,
            due=CASE WHEN ?2='deferred' THEN ?3 ELSE due END, code=coalesce(?4,code),
            enhanced=coalesce(?5,enhanced), sending=0 WHERE submission=?1 AND sending=1";
        match ended {
            Ended::Final(reply) => {
                let state = match class(reply)? {
                    2 => "accepted",
                    4 => "deferred",
                    _ => "refused",
                };
                current(&tx, attempt, "sending")?;
                tx.execute(
                    settle,
                    params![attempt.seq, state, retry_at, reply.code, enhanced(reply)],
                )?;
            }
            Ended::Unknown => {
                current(&tx, attempt, "sending")?;
                tx.execute(
                    settle,
                    params![
                        attempt.seq,
                        "unknown",
                        retry_at,
                        None::<u16>,
                        None::<String>
                    ],
                )?;
            }
            Ended::NotSent(replies) => {
                current(&tx, attempt, "prepared")?;
                for (address, reply) in replies {
                    let state = if class(*reply)? == 5 {
                        "refused"
                    } else {
                        "deferred"
                    };
                    let updated = tx.execute(
                        &format!("{settle} AND address=?6"),
                        params![
                            attempt.seq,
                            state,
                            retry_at,
                            reply.code,
                            enhanced(*reply),
                            address
                        ],
                    )?;
                    if updated != 1 {
                        return Err(Error::InvalidInput);
                    }
                }
                tx.execute(
                    settle,
                    params![
                        attempt.seq,
                        "deferred",
                        retry_at,
                        None::<u16>,
                        None::<String>
                    ],
                )?;
            }
        }
        tx.execute(
            "UPDATE submission SET phase='idle' WHERE seq=?",
            [attempt.seq],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Apply a user decision to recipients outside any attempt. All or nothing.
    pub fn resolve_recipients(
        &mut self,
        account: u64,
        id: [u8; 16],
        addresses: &[&str],
        resolution: Resolution,
        now: u64,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        resolve(&tx, account, id, addresses, resolution, now)?;
        Ok(tx.commit()?)
    }

    /// The oldest message that somebody accepted and whose copy is still missing in the Sent
    /// folder. Counts the try before anything is sent.
    pub fn claim_copy(&mut self, account: u64) -> Result<Option<Filing>> {
        let tx = self.db.transaction()?;
        let claimed = tx.query_row(
            "UPDATE submission SET copy_tries=copy_tries+1 WHERE seq=(SELECT seq FROM submission s
            WHERE account=? AND copy='wanted' AND copy_tries<? AND EXISTS(SELECT 1
            FROM submission_recipient WHERE submission=s.seq AND state='accepted')
            ORDER BY seq LIMIT 1) RETURNING seq,copy_tries",
            params![account.to_be_bytes(), MAX_COPIES],
            |r| Ok((r.get(0)?, r.get(1)?)),
        );
        let Some((seq, tries)) = claimed.optional()? else {
            return Ok(None);
        };
        let message = message(&tx, seq)?;
        tx.commit()?;
        Ok(Some(Filing {
            seq,
            tries,
            message,
        }))
    }

    /// How filing the copy ended. After the last try the user has to know.
    pub fn end_copy(&mut self, filing: &Filing, filed: Filed) -> Result<()> {
        let copy = match filed {
            Filed::Yes => "none",
            Filed::NotYet if filing.tries < MAX_COPIES => return Ok(()),
            Filed::NotYet | Filed::Never => "failed",
        };
        let end = "UPDATE submission SET copy=? WHERE seq=? AND copy='wanted'";
        self.db.execute(end, params![copy, filing.seq])?;
        Ok(())
    }

    /// Every message of an account with its recipients, oldest first.
    pub fn outbox(&self, account: u64) -> Result<Vec<Submission>> {
        let mut stmt = self.db.prepare(&format!(
            "SELECT s.id,{RECIPIENT} FROM submission s JOIN submission_recipient r
                ON r.submission=s.seq WHERE s.account=? ORDER BY s.seq,r.address"
        ))?;
        let rows = stmt.query_map([account.to_be_bytes()], |r| {
            Ok((r.get::<_, [u8; 16]>(0)?, recipient(r, 1)?))
        })?;
        let mut outbox: Vec<Submission> = Vec::new();
        for row in rows {
            let (id, recipient) = row?;
            match outbox.last_mut() {
                Some(last) if last.id == id => last.recipients.push(recipient),
                _ => outbox.push(Submission {
                    id,
                    recipients: vec![recipient],
                }),
            }
        }
        Ok(outbox)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RecipientState::*;
    use std::collections::HashMap;

    const ACCOUNT: u64 = 7;

    fn open() -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let pass = "synthetic test passphrase";
        Store::create(&dir, pass).unwrap();
        let store = Store::unlock(&dir, pass).unwrap();
        (tmp, store)
    }

    fn reply(code: u16) -> Reply {
        Reply {
            code,
            enhanced: None,
        }
    }

    fn queue(store: &mut Store, account: u64, id: u8, recipients: &[&str]) -> Result<()> {
        let out = Outgoing {
            id: [id; 16],
            sender: "me@example.test",
            recipients,
            message: b"synthetic frozen message",
        };
        store.queue(account, &out, 0)
    }

    fn states(store: &Store) -> Vec<Vec<(String, RecipientState)>> {
        let outbox = store.outbox(ACCOUNT).unwrap();
        let states = outbox
            .into_iter()
            .map(|s| s.recipients.into_iter().map(|r| (r.address, r.state)));
        states.map(Iterator::collect).collect()
    }

    fn expect(list: &[(&str, RecipientState)]) -> Vec<Vec<(String, RecipientState)>> {
        vec![list.iter().map(|(a, s)| (a.to_string(), *s)).collect()]
    }

    fn chunks(store: &Store) -> i64 {
        let sql = "SELECT count(*) FROM submission_chunk";
        store.db.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn each_boundary_recovers_without_a_blind_resend() {
        let (_tmp, mut store) = open();
        queue(&mut store, ACCOUNT, 1, &["c", "a", "b"]).unwrap();

        // A crash before the acknowledgement: no content was sent, so all stay queued.
        let first = store.claim_submission(ACCOUNT, 0).unwrap().unwrap();
        assert_eq!(
            (first.recipients.clone(), &first.message[..]),
            (
                vec!["a".to_string(), "b".into(), "c".into()],
                &b"synthetic frozen message"[..]
            )
        );
        assert!(
            store.claim_submission(ACCOUNT, 0).unwrap().is_none(),
            "one attempt per account"
        );
        recover(&store.db).unwrap();
        assert_eq!(
            states(&store),
            expect(&[("a", Queued), ("b", Queued), ("c", Queued)])
        );
        let rcpt = [("a", reply(250)), ("b", reply(450)), ("c", reply(550))];
        assert_eq!(
            store.begin_content(&first, &rcpt, 60),
            Err(Error::Conflict),
            "stale attempt"
        );

        // A crash after the acknowledgement: a may hold the message now.
        let second = store.claim_submission(ACCOUNT, 0).unwrap().unwrap();
        store.begin_content(&second, &rcpt, 60).unwrap();
        recover(&store.db).unwrap();
        assert_eq!(
            states(&store),
            expect(&[("a", Unknown), ("b", Deferred), ("c", Refused)])
        );

        // Unknown is never claimed again. b becomes due at 60.
        assert_eq!(store.next_submission(ACCOUNT).unwrap(), Some(60));
        assert_eq!(store.next_submission(ACCOUNT + 1).unwrap(), None);
        assert!(store.claim_submission(ACCOUNT, 59).unwrap().is_none());
        let third = store.claim_submission(ACCOUNT, 60).unwrap().unwrap();
        assert_eq!(third.recipients, ["b"]);
        store
            .begin_content(&third, &[("b", reply(250))], 120)
            .unwrap();
        store.end_attempt(&third, Ended::Unknown, 120).unwrap();
        assert_eq!(
            states(&store),
            expect(&[("a", Unknown), ("b", Unknown), ("c", Refused)])
        );
        assert!(store.claim_submission(ACCOUNT, 1000).unwrap().is_none());
        assert_eq!(store.next_submission(ACCOUNT).unwrap(), None);

        // Only the user resolves unknown recipients. The bytes stay until nobody can need them.
        assert_eq!(chunks(&store), 1);
        store
            .resolve_recipients(ACCOUNT, [1; 16], &["a"], Resolution::SendAgain, 130)
            .unwrap();
        store
            .resolve_recipients(ACCOUNT, [1; 16], &["b"], Resolution::MarkSent, 130)
            .unwrap();
        let fourth = store.claim_submission(ACCOUNT, 130).unwrap().unwrap();
        assert_eq!(fourth.recipients, ["a"]);
        store
            .begin_content(&fourth, &[("a", reply(250))], 190)
            .unwrap();
        let done = Reply {
            code: 250,
            enhanced: Some((2, 0, 0)),
        };
        store.end_attempt(&fourth, Ended::Final(done), 190).unwrap();
        assert_eq!(
            states(&store),
            expect(&[("a", Accepted), ("b", Accepted), ("c", Refused)])
        );

        // A repeated Send of a finished message queues nothing, before and after cleanup.
        assert_eq!(chunks(&store), 1);
        queue(&mut store, ACCOUNT, 1, &["c"]).unwrap();
        assert!(store.clean(1).unwrap() && !store.clean(1).unwrap());
        assert_eq!(chunks(&store), 0);
        queue(&mut store, ACCOUNT, 1, &["c", "a", "b"]).unwrap();
        assert_eq!(store.outbox(ACCOUNT).unwrap().len(), 1);
    }

    #[test]
    fn a_clock_that_was_set_back_holds_nothing_up() {
        let (_tmp, mut store) = open();
        let out = |id| Outgoing {
            id: [id; 16],
            sender: "me@example.test",
            recipients: &["a"],
            message: b"synthetic frozen message",
        };
        let ahead = 7 * 3600;
        for (account, id, due) in [(ACCOUNT, 1, ahead), (ACCOUNT, 2, 105), (8, 1, ahead)] {
            store.queue(account, &out(id), due).unwrap();
        }
        store.limit_waits(ACCOUNT, 100, 10, 1000).unwrap();
        // What waits for its own time goes on waiting, and so does another account.
        assert_eq!(store.next_submission(ACCOUNT), Ok(Some(105)));
        assert_eq!(store.next_submission(8), Ok(Some(ahead)));
        let second = store.claim_submission(ACCOUNT, 109).unwrap().unwrap();
        store
            .end_attempt(&second, Ended::NotSent(&[]), ahead)
            .unwrap();
        assert!(store.claim_submission(ACCOUNT, 109).unwrap().is_none());
        // The first one can be taken back for as long as always.
        let first = store.claim_submission(ACCOUNT, 110).unwrap().unwrap();
        store.end_attempt(&first, Ended::NotSent(&[]), 900).unwrap();

        store.limit_waits(ACCOUNT, 110, 10, 1000).unwrap();
        let due = |store: &Store| -> Vec<_> {
            let all = store.outbox(ACCOUNT).unwrap().into_iter();
            all.map(|one| one.recipients[0].due).collect()
        };
        assert_eq!(due(&store), [900, 1110]);
        let writes = store.writes();
        store.limit_waits(ACCOUNT, 110, 10, 1000).unwrap();
        assert_eq!(store.writes(), writes);
    }

    #[test]
    fn deferred_recipients_stop_at_the_bound_until_the_user_decides() {
        let (_tmp, mut store) = open();
        queue(&mut store, ACCOUNT, 2, &["d"]).unwrap();
        for n in 0..u64::from(MAX_ATTEMPTS) {
            let attempt = store.claim_submission(ACCOUNT, n * 10).unwrap().unwrap();
            assert_eq!(u64::from(attempt.tries), n + 1);
            store
                .end_attempt(&attempt, Ended::NotSent(&[]), n * 10 + 10)
                .unwrap();
        }
        assert!(
            store
                .claim_submission(ACCOUNT, u64::MAX >> 1)
                .unwrap()
                .is_none()
        );
        let outbox = store.outbox(ACCOUNT).unwrap();
        let status = &outbox[0].recipients[0];
        assert_eq!((status.state, status.attempts), (Deferred, MAX_ATTEMPTS));
        store
            .resolve_recipients(ACCOUNT, [2; 16], &["d"], Resolution::SendAgain, 500)
            .unwrap();
        assert_eq!(
            store
                .claim_submission(ACCOUNT, 500)
                .unwrap()
                .unwrap()
                .recipients,
            ["d"]
        );
    }

    #[test]
    fn invalid_or_conflicting_requests_change_nothing() {
        let (_tmp, mut store) = open();
        queue(&mut store, ACCOUNT, 3, &["x", "y"]).unwrap();
        queue(&mut store, ACCOUNT, 3, &["y", "x"]).unwrap();
        assert_eq!(queue(&mut store, ACCOUNT, 3, &["x"]), Err(Error::Conflict));
        let other = Outgoing {
            id: [3; 16],
            sender: "me@example.test",
            recipients: &["x", "y"],
            message: b"different",
        };
        assert_eq!(store.queue(ACCOUNT, &other, 0), Err(Error::Conflict));
        for bad in [&["x\r\nRSET"][..], &["<x>"], &[""], &["x", "x"], &[]] {
            assert_eq!(
                queue(&mut store, ACCOUNT, 4, bad),
                Err(Error::InvalidInput),
                "{bad:?}"
            );
        }
        let big = vec![b'x'; MAX_MESSAGE + 1];
        let oversized = Outgoing {
            id: [5; 16],
            sender: "me@example.test",
            recipients: &["x"],
            message: &big,
        };
        assert_eq!(
            store.queue(ACCOUNT, &oversized, 0),
            Err(Error::InvalidInput)
        );
        assert_eq!(store.outbox(ACCOUNT).unwrap().len(), 1);

        let attempt = store.claim_submission(ACCOUNT, 0).unwrap().unwrap();
        for rcpt in [
            &[("x", reply(250))][..],
            &[("x", reply(450)), ("y", reply(550))],
            &[("x", reply(354)), ("y", reply(250))],
            &[("x", reply(250)), ("x", reply(250))],
        ] {
            assert_eq!(
                store.begin_content(&attempt, rcpt, 9),
                Err(Error::InvalidInput)
            );
        }
        assert_eq!(
            store.resolve_recipients(ACCOUNT, [3; 16], &["x"], Resolution::Cancel, 0),
            Err(Error::Conflict)
        );
        store
            .begin_content(&attempt, &[("x", reply(250)), ("y", reply(250))], 9)
            .unwrap();
        assert_eq!(
            store.end_attempt(&attempt, Ended::NotSent(&[]), 9),
            Err(Error::Conflict)
        );
        assert_eq!(
            store.end_attempt(&attempt, Ended::Final(reply(999)), 9),
            Err(Error::InvalidInput)
        );
        store
            .end_attempt(&attempt, Ended::Final(reply(554)), 9)
            .unwrap();
        assert_eq!(states(&store), expect(&[("x", Refused), ("y", Refused)]));
        assert_eq!(
            store.resolve_recipients(ACCOUNT, [3; 16], &["x"], Resolution::SendAgain, 0),
            Err(Error::Conflict)
        );
    }

    #[test]
    fn interrupted_attempts_reach_the_bound_and_can_be_sent_again() {
        let (_tmp, mut store) = open();
        queue(&mut store, ACCOUNT, 3, &["e"]).unwrap();
        for _ in 0..MAX_ATTEMPTS {
            store.claim_submission(ACCOUNT, 0).unwrap().unwrap();
            recover(&store.db).unwrap();
        }
        assert!(store.claim_submission(ACCOUNT, 0).unwrap().is_none());
        assert_eq!(states(&store), expect(&[("e", Deferred)]));
        store
            .resolve_recipients(ACCOUNT, [3; 16], &["e"], Resolution::SendAgain, 0)
            .unwrap();
        assert!(store.claim_submission(ACCOUNT, 0).unwrap().is_some());
    }

    /// Random queues, attempts, crashes and user decisions over many accounts. The test counts
    /// possible deliveries itself: content sent with a 2xx or unknown outcome, or a crash
    /// while sending. A recipient may hold the message at most once per user resend.
    #[test]
    fn no_recipient_gets_a_message_twice_without_the_user() {
        let (_tmp, mut store) = open();
        store.db.execute_batch("PRAGMA synchronous=OFF").unwrap();
        let names = ["a", "b", "c", "d"];
        let mut possible: HashMap<(u64, i64, String), u32> = HashMap::new();
        let mut again: HashMap<(u64, i64, String), u32> = HashMap::new();
        let (mut crashes, mut resends, mut accepted, mut bounded) = (0, 0, 0, 0);
        for account in 1..=60u64 {
            let mut state = account.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut random = |n: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 20) % n
            };
            let (mut now, mut queued) = (0u64, 0u8);
            let mut current: Option<(Attempt, Vec<String>)> = None;
            for _ in 0..160 {
                match random(8) {
                    0 if queued < 4 => {
                        let mut chosen: Vec<&str> =
                            names.iter().copied().filter(|_| random(2) == 0).collect();
                        if chosen.is_empty() {
                            chosen.push("a");
                        }
                        queue(&mut store, account, queued, &chosen).unwrap();
                        queued += 1;
                    }
                    1 | 2 if current.is_none() => {
                        let before: HashMap<(i64, String), (String, i64, i64)> = store
                            .db
                            .prepare("SELECT submission,address,state,due,attempts FROM submission_recipient")
                            .unwrap()
                            .query_map([], |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?, r.get(4)?))))
                            .unwrap()
                            .map(|row| row.unwrap())
                            .collect();
                        if let Some(attempt) = store.claim_submission(account, now).unwrap() {
                            for address in &attempt.recipients {
                                let (state, due, attempts) =
                                    &before[&(attempt.seq, address.clone())];
                                assert!(
                                    matches!(state.as_str(), "queued" | "deferred"),
                                    "claimed {state}"
                                );
                                assert!(*due <= now as i64 && *attempts < i64::from(MAX_ATTEMPTS));
                            }
                            current = Some((attempt, Vec::new()));
                        } else {
                            bounded += u32::from(queued > 0);
                        }
                    }
                    3 | 4 if current.as_ref().is_some_and(|(_, sent)| sent.is_empty()) => {
                        let (attempt, _) = current.take().unwrap();
                        let codes = [250, 450, 550];
                        let rcpt: Vec<(&str, Reply)> = attempt
                            .recipients
                            .iter()
                            .map(|a| (a.as_str(), reply(codes[random(3) as usize])))
                            .collect();
                        let to: Vec<String> = rcpt
                            .iter()
                            .filter(|(_, r)| r.code == 250)
                            .map(|(a, _)| a.to_string())
                            .collect();
                        if !to.is_empty() && random(4) > 0 {
                            store.begin_content(&attempt, &rcpt, now + 30).unwrap();
                            current = Some((attempt, to));
                        } else {
                            let listed = &rcpt[..random(rcpt.len() as u64 + 1) as usize];
                            store
                                .end_attempt(&attempt, Ended::NotSent(listed), now + 30)
                                .unwrap();
                        }
                    }
                    5 if current.as_ref().is_some_and(|(_, sent)| !sent.is_empty()) => {
                        let (attempt, to) = current.take().unwrap();
                        let (ended, delivered) = match random(4) {
                            0 => (Ended::Final(reply(451)), false),
                            1 => (Ended::Final(reply(554)), false),
                            2 => (Ended::Unknown, true),
                            _ => (Ended::Final(reply(250)), true),
                        };
                        accepted +=
                            u32::from(matches!(ended, Ended::Final(Reply { code: 250, .. })));
                        store.end_attempt(&attempt, ended, now + 30).unwrap();
                        for address in to.into_iter().filter(|_| delivered) {
                            *possible.entry((account, attempt.seq, address)).or_default() += 1;
                        }
                    }
                    6 => {
                        recover(&store.db).unwrap();
                        if let Some((attempt, to)) = current.take() {
                            crashes += u32::from(!to.is_empty());
                            for address in to {
                                *possible.entry((account, attempt.seq, address)).or_default() += 1;
                            }
                        }
                    }
                    _ => {
                        now += random(100);
                        let open: Vec<(i64, [u8; 16], String, String)> = store
                            .db
                            .prepare(
                                "SELECT s.seq,s.id,r.address,r.state FROM submission s JOIN submission_recipient r
                                ON r.submission=s.seq WHERE s.account=? AND r.sending=0 AND r.state IN ('deferred','unknown')",
                            )
                            .unwrap()
                            .query_map([account.to_be_bytes()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                            .unwrap()
                            .map(|row| row.unwrap())
                            .collect();
                        if let Some((seq, id, address, state)) =
                            open.get(random(open.len() as u64 + 1) as usize)
                        {
                            let choice = [
                                Resolution::SendAgain,
                                Resolution::MarkSent,
                                Resolution::Cancel,
                            ][random(3) as usize];
                            store
                                .resolve_recipients(account, *id, &[address], choice, now)
                                .unwrap();
                            if matches!(choice, Resolution::SendAgain) {
                                resends += u32::from(state == "unknown");
                                *again.entry((account, *seq, address.clone())).or_default() += 1;
                            }
                        }
                    }
                }
                for (key, count) in &possible {
                    let allowed = 1 + again.get(key).copied().unwrap_or(0);
                    assert!(
                        *count <= allowed,
                        "{key:?} may hold the message {count} times, allowed {allowed}"
                    );
                }
                while purge(&store.db).unwrap() {}
                let stale: i64 = store
                    .db
                    .query_row(
                        "SELECT count(*) FROM submission s WHERE EXISTS(SELECT 1 FROM submission_chunk
                        WHERE submission=s.seq) != EXISTS(SELECT 1 FROM submission_recipient
                        WHERE submission=s.seq AND state IN ('queued','deferred','unknown'))",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(
                    stale, 0,
                    "message bytes kept exactly while someone may still need them"
                );
            }
        }
        println!(
            "crashes while sending {crashes}, resends after unknown {resends}, accepted {accepted}, nothing due {bounded}"
        );
        // Seeded, so these counts are fixed. They guard against a path no longer being reached.
        assert!(crashes > 50 && resends > 25 && accepted > 15 && bounded > 500);
    }
}
