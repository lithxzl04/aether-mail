//! Marking mail as read and starring it (ADR-0019). A change waits in its folder's queue, and
//! readers see it at once. The stored flags stay the server's until it confirms the change.
use crate::{
    Error, Result, Store, Wish,
    moving::{arrived, leaving},
    sync::{millis, split},
};
use aether_core::Scope;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::{
    collections::{BTreeSet, HashMap},
    time::Duration,
};

/// A change the user asked for. Doing it twice has the same effect as doing it once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mutation {
    /// The message, as the adapter names it.
    pub id: String,
    pub flag: String,
    pub on: bool,
}

impl Mutation {
    /// The stored form is `+flag id` or `-flag id`.
    fn encode(&self) -> Vec<u8> {
        let sign = if self.on { '+' } else { '-' };
        format!("{sign}{} {}", self.flag, self.id).into_bytes()
    }

    /// `None` for anything else.
    pub fn decode(payload: &[u8]) -> Option<Self> {
        let (change, id) = std::str::from_utf8(payload).ok()?.split_once(' ')?;
        let (on, flag) = match (change.strip_prefix('+'), change.strip_prefix('-')) {
            (Some(flag), _) => (true, flag),
            (_, Some(flag)) => (false, flag),
            _ => return None,
        };
        (!flag.is_empty() && !id.is_empty()).then(|| Self {
            id: id.to_owned(),
            flag: flag.to_owned(),
            on,
        })
    }

    fn apply(&self, flags: &mut BTreeSet<String>) {
        match self.on {
            true => flags.insert(self.flag.clone()),
            false => flags.remove(&self.flag),
        };
    }
}

/// The number and the stored flags of a visible message.
pub(crate) fn find(
    tx: &Transaction,
    scope: Scope,
    id: &str,
) -> Result<Option<(i64, BTreeSet<String>)>> {
    let found = tx.query_row(
        "SELECT local_id,flags FROM message m JOIN scope s ON s.account=m.account AND s.id=m.scope
        WHERE m.account=? AND m.scope=? AND m.remote_id=?
        AND m.born<=s.visible AND +m.seen>=s.visible",
        params![scope.account.to_be_bytes(), scope.id.to_be_bytes(), id],
        |r| Ok((r.get(0)?, split(r.get(1)?))),
    );
    Ok(found.optional()?)
}

/// Lets the changes that a new scan held up go on, once it is published. An ID names the same
/// message as before, but a change for one that is gone could never be sent. A move is done then.
pub(crate) fn resume(tx: &Transaction, scope: Scope) -> Result<()> {
    let key = [scope.account.to_be_bytes(), scope.id.to_be_bytes()];
    let mut held = tx.prepare(
        "SELECT seq,payload FROM intent WHERE account=? AND scope=? AND state='blocked'",
    )?;
    let held = held.query_map(key, |r| Ok((r.get(0)?, r.get(1)?)))?;
    for (seq, payload) in held.collect::<rusqlite::Result<Vec<(i64, Vec<u8>)>>>()? {
        let wish = Wish::decode(&payload);
        let gone = match &wish {
            Some(wish) => find(tx, scope, wish.id())?.is_none(),
            // Whoever sends it refuses it.
            None => false,
        };
        tx.execute(
            match (gone, wish) {
                (true, Some(Wish::Move(_))) => "DELETE FROM intent WHERE seq=?",
                (true, _) => "UPDATE intent SET state='refused',refusal='gone' WHERE seq=?",
                (false, _) => {
                    "UPDATE intent SET state='pending',generation=(SELECT generation FROM scope s
                    WHERE s.account=intent.account AND s.id=intent.scope) WHERE seq=?"
                }
            },
            [seq],
        )?;
    }
    Ok(())
}

/// What the user asked for and the server has not confirmed, by account, scope and message, each
/// in the order of asking.
pub(crate) type Waiting = HashMap<([u8; 8], [u8; 8], String), Vec<Mutation>>;

pub(crate) fn waiting(db: &Connection) -> Result<Waiting> {
    let mut waiting = Waiting::new();
    // shortcut: reads the whole queue. Look up single messages if someone changes very many
    // while there is no network.
    let mut queue = db.prepare(
        "SELECT account,scope,payload FROM intent
        WHERE state IN ('pending','uncertain','blocked') ORDER BY seq",
    )?;
    let mut rows = queue.query([])?;
    while let Some(row) = rows.next()? {
        if let Some(change) = Mutation::decode(row.get_ref(2)?.as_blob().unwrap_or_default()) {
            let key = (row.get(0)?, row.get(1)?, change.id.clone());
            waiting.entry(key).or_default().push(change);
        }
    }
    Ok(waiting)
}

pub(crate) fn overlay(flags: &mut BTreeSet<String>, changes: Option<&Vec<Mutation>>) {
    changes.into_iter().flatten().for_each(|c| c.apply(flags));
}

/// Adds to the end of a folder's queue. A position that is void or not there yet holds it.
pub(crate) fn queue(
    tx: &Transaction,
    scope: Scope,
    payload: &[u8],
    not_before: Duration,
) -> Result<()> {
    let mut id = [0; 16];
    getrandom::fill(&mut id).map_err(|_| Error::Io(std::io::ErrorKind::Other))?;
    tx.execute(
        "INSERT INTO intent(account,scope,id,payload,state,generation,wait)
        SELECT account,id,?3,?4,iif(cursor IS NULL,'blocked','pending'),generation,?5
        FROM scope WHERE account=?1 AND id=?2",
        params![
            scope.account.to_be_bytes(),
            scope.id.to_be_bytes(),
            id,
            payload,
            millis(not_before)
        ],
    )?;
    Ok(())
}

impl Store {
    /// Queues a change unless it would change nothing. Replaces what was asked for before and has
    /// not been sent. Returns false if the message is gone or about to be moved.
    pub fn set_flag(&mut self, scope: Scope, change: &Mutation) -> Result<bool> {
        let bad = |c: char| c.is_whitespace() || c.is_control();
        if change.flag.is_empty() || change.flag.contains(bad) || change.id.is_empty() {
            return Err(Error::InvalidInput);
        }
        let (account, folder) = (scope.account.to_be_bytes(), scope.id.to_be_bytes());
        let payload = change.encode();
        let opposite = Mutation {
            on: !change.on,
            ..change.clone()
        };
        let tx = self.db.transaction()?;
        let Some((_, mut flags)) = find(&tx, scope, &change.id)? else {
            return Ok(false);
        };
        // It would be sent after the move, when the message has another ID.
        if leaving(&tx, scope, &change.id)? {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM intent WHERE account=? AND scope=? AND state IN ('pending','blocked')
            AND payload IN (?,?)",
            params![account, folder, payload, opposite.encode()],
        )?;
        // What is left was sent already, with an effect that is not known yet.
        let key = (account, folder, change.id.clone());
        overlay(&mut flags, waiting(&tx)?.get(&key));
        if flags.contains(&change.flag) != change.on {
            queue(&tx, scope, &payload, Duration::ZERO)?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Ends a claimed change that the server confirmed. What it did is stored in the same step,
    /// so a reader never sees the old state again.
    pub fn resolve(&mut self, scope: Scope, id: [u8; 16]) -> Result<()> {
        let tx = self.db.transaction()?;
        let payload: Option<Vec<u8>> = tx
            .query_row(
                "DELETE FROM intent WHERE account=? AND scope=? AND id=? AND state='uncertain'
                RETURNING payload",
                params![scope.account.to_be_bytes(), scope.id.to_be_bytes(), id],
                |r| r.get(0),
            )
            .optional()?;
        let wish = Wish::decode(&payload.ok_or(Error::Conflict)?);
        if let Some(wish) = wish
            && let Some((message, mut flags)) = find(&tx, scope, wish.id())?
        {
            match wish {
                Wish::Flag(change) => {
                    change.apply(&mut flags);
                    let flags: Vec<_> = flags.into_iter().collect();
                    tx.execute(
                        "UPDATE message SET flags=? WHERE local_id=?",
                        params![flags.join(" "), message],
                    )?;
                }
                Wish::Move(wish) => arrived(&tx, scope, message, wish.to)?,
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Forgets the refused changes up to `last`, which the user has been told about. See
    /// [`crate::Reader::refused`].
    pub fn dismiss(&mut self, last: i64) -> Result<()> {
        self.db.execute(
            "DELETE FROM intent WHERE state='refused' AND seq<=?",
            [last],
        )?;
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        Asked, Change, Envelope, Goal, Marks, Move, OperationState, Page, Place, Reader, Refusal,
    };
    use std::collections::BTreeMap;

    const PASS: &str = "synthetic flag test";
    const SEEN: &str = "$seen";
    const STAR: &str = "$flagged";

    pub fn open() -> (tempfile::TempDir, Store, Reader, Scope) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        Store::create(&dir, PASS).unwrap();
        let (mut store, reader) = Store::unlock_for_reading(&dir, PASS).unwrap();
        let scope = store.bind(7, "INBOX").unwrap();
        (tmp, store, reader, scope)
    }

    pub fn change(id: &str, flag: &str, on: bool) -> Mutation {
        Mutation {
            id: id.into(),
            flag: flag.into(),
            on,
        }
    }

    /// Names the mailboxes of a folder by what they are for.
    pub fn places(store: &mut Store, folder: &str, roles: &[(&str, &str)]) -> Scope {
        let scope = store.bind(7, folder).unwrap();
        let place = |&(remote, role): &(&str, &str)| Place {
            remote: remote.into(),
            name: folder.into(),
            role: (!role.is_empty()).then(|| role.into()),
        };
        let places: Vec<_> = roles.iter().map(place).collect();
        store.describe(scope, &places).unwrap();
        scope
    }

    fn marks(flags: &BTreeSet<String>) -> Marks {
        Marks {
            flags: flags.clone(),
            ..Marks::default()
        }
    }

    pub type Mail = BTreeMap<String, BTreeSet<String>>;

    /// Scans the folder again and stores what the server has.
    pub fn scan(store: &mut Store, scope: Scope, server: &Mail) {
        let base = store.checkpoint(scope).unwrap();
        let base = store.apply(&base, Page::Reset, &[]).unwrap();
        finish(store, server, base);
    }

    fn finish(store: &mut Store, server: &Mail, base: aether_core::Checkpoint) {
        let envelope = Envelope::default();
        let marks: Vec<_> = server.iter().map(|(id, f)| (id, marks(f))).collect();
        let puts: Vec<_> = marks
            .iter()
            .map(|(id, marks)| Change::Put {
                id,
                body: id,
                envelope: &envelope,
                marks,
            })
            .collect();
        store
            .apply(&base, Page::Complete("s".into()), &puts)
            .unwrap();
    }

    /// What a list shows.
    pub fn shown(reader: &mut Reader) -> Mail {
        let inbox = reader.mailboxes().unwrap()[0].id;
        let (spots, _) = reader.order(&[inbox], None, 100).unwrap();
        let ids: Vec<_> = spots.into_iter().map(|(_, id)| id).collect();
        let rows = reader.rows(&ids).unwrap();
        assert_eq!(
            reader.unread(&ids).unwrap(),
            rows.iter().filter(|r| !r.flags.contains(SEEN)).count()
        );
        let rows = rows.into_iter();
        rows.map(|row| (row.remote, row.flags)).collect()
    }

    pub fn mail(flags: &[(&str, &[&str])]) -> Mail {
        let set = |flags: &[&str]| flags.iter().map(|&f| f.to_owned()).collect();
        flags.iter().map(|(id, f)| ((*id).into(), set(f))).collect()
    }

    fn head(store: &Store, scope: Scope) -> Option<(Mutation, OperationState)> {
        let (op, state) = store.outstanding(scope).unwrap()?;
        Some((Mutation::decode(&op.payload).unwrap(), state))
    }

    #[test]
    fn what_was_not_sent_is_replaced() {
        let (_tmp, mut store, mut reader, scope) = open();
        scan(&mut store, scope, &mail(&[("a", &[SEEN]), ("b", &[])]));
        // Already so.
        assert_eq!(store.set_flag(scope, &change("a", SEEN, true)), Ok(true));
        assert_eq!(head(&store, scope), None);
        // There and back again.
        assert_eq!(store.set_flag(scope, &change("b", STAR, true)), Ok(true));
        assert_eq!(shown(&mut reader), mail(&[("a", &[SEEN]), ("b", &[STAR])]));
        // The server's flags are not touched.
        assert!(store.marks(scope, "b").unwrap().unwrap().flags.is_empty());
        assert_eq!(store.set_flag(scope, &change("b", STAR, false)), Ok(true));
        assert_eq!(head(&store, scope), None);
        // Once it was sent, only another change can take it back.
        store.set_flag(scope, &change("b", STAR, true)).unwrap();
        let sent = store.claim(scope).unwrap().unwrap().id;
        store.set_flag(scope, &change("b", STAR, false)).unwrap();
        store.set_flag(scope, &change("b", SEEN, true)).unwrap();
        assert_eq!(shown(&mut reader), mail(&[("a", &[SEEN]), ("b", &[SEEN])]));
        store.resolve(scope, sent).unwrap();
        assert_eq!(store.resolve(scope, sent), Err(Error::Conflict));
        assert!(
            store
                .marks(scope, "b")
                .unwrap()
                .unwrap()
                .flags
                .contains(STAR)
        );
        let next = (change("b", STAR, false), OperationState::Pending);
        assert_eq!(head(&store, scope), Some(next));

        assert_eq!(store.set_flag(scope, &change("c", SEEN, true)), Ok(false));
        let other = Scope { id: 99, ..scope };
        assert_eq!(store.set_flag(other, &change("a", SEEN, true)), Ok(false));
        for (id, flag) in [("", SEEN), ("a", ""), ("a", "x y"), ("a", "x\n")] {
            let nonsense = store.set_flag(scope, &change(id, flag, true));
            assert_eq!(nonsense, Err(Error::InvalidInput));
        }
    }

    #[test]
    fn a_new_scan_holds_changes_only_until_it_is_published() {
        let (_tmp, mut store, mut reader, scope) = open();
        let server = mail(&[("a", &[]), ("b", &[])]);
        scan(&mut store, scope, &server);
        for id in ["a", "b"] {
            store.set_flag(scope, &change(id, SEEN, true)).unwrap();
        }
        let base = store.checkpoint(scope).unwrap();
        let base = store.apply(&base, Page::Reset, &[]).unwrap();
        // One that is asked for meanwhile waits too, and shows.
        store.set_flag(scope, &change("a", STAR, true)).unwrap();
        assert!(store.claim(scope).unwrap().is_none());
        let all = mail(&[("a", &[STAR, SEEN]), ("b", &[SEEN])]);
        assert_eq!(shown(&mut reader), all);
        // Somebody deleted b.
        finish(&mut store, &mail(&[("a", &[])]), base);
        assert_eq!(shown(&mut reader), mail(&[("a", &[STAR, SEEN])]));
        for flag in [SEEN, STAR] {
            let next = (change("a", flag, true), OperationState::Pending);
            assert_eq!(head(&store, scope), Some(next));
            let id = store.claim(scope).unwrap().unwrap().id;
            // The generation is the new one, so this one could go back to the queue.
            store.release(scope, id).unwrap();
            assert_eq!(store.claim(scope).unwrap().unwrap().id, id);
            store.resolve(scope, id).unwrap();
        }
        let refused = store.refused(scope).unwrap();
        assert_eq!((refused.len(), refused[0].1), (1, Refusal::Gone));

        // The user is told once.
        let (count, last) = reader.refused().unwrap();
        assert_eq!(count, 1);
        store.dismiss(last - 1).unwrap();
        assert_eq!(reader.refused().unwrap(), (1, last));
        store.dismiss(last).unwrap();
        assert_eq!(reader.refused().unwrap(), (0, 0));

        // Also if nothing waited before the scan.
        let base = store.checkpoint(scope).unwrap();
        store.apply(&base, Page::Reset, &[]).unwrap();
        store.set_flag(scope, &change("a", SEEN, false)).unwrap();
        let held = (change("a", SEEN, false), OperationState::Blocked);
        assert_eq!(head(&store, scope), Some(held));
        assert!(store.claim(scope).unwrap().is_none());
    }

    /// The list always shows the last wish for each flag, leaves out what is about to be moved,
    /// and otherwise shows what the server said.
    #[test]
    fn random_changes_match_a_model() {
        const IDS: [&str; 4] = ["a", "b", "c", "d"];
        let mut seed = 7u64;
        let mut below = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % n
        };
        let (_tmp, mut store, mut reader, scope) = open();
        let mut server: Mail = mail(&[("a", &[]), ("b", &[SEEN]), ("c", &[STAR]), ("d", &[])]);
        scan(&mut store, scope, &server);
        places(&mut store, "Trash", &[("", "trash")]);
        let mut stored = server.clone();
        // Wishes that are not settled yet, and the one that was sent.
        let mut wishes: Vec<Wish> = Vec::new();
        let mut sent: Option<([u8; 16], Wish)> = None;
        // Each kind of outcome that is worth reaching.
        let mut seen = [0; 6];
        for _ in 0..1000 {
            let first = usize::from(sent.is_some());
            let id = IDS[below(4) as usize];
            let moved = |w: &Wish| matches!(w, Wish::Move(w) if w.id == id);
            match below(11) {
                0..=2 => {
                    let wish = change(id, [SEEN, STAR][below(2) as usize], below(2) == 0);
                    let stays = stored.contains_key(id) && !wishes.iter().any(moved);
                    assert_eq!(store.set_flag(scope, &wish), Ok(stays));
                    if stays {
                        let same = |w: &Wish| {
                            matches!(w, Wish::Flag(w)
                            if (&w.id, &w.flag) == (&wish.id, &wish.flag))
                        };
                        unsent(&mut wishes, first, &|w| !same(w));
                        let mut now = stored[id].clone();
                        for w in wishes.iter().filter(|w| same(w)) {
                            apply(w, &mut now);
                        }
                        if now.contains(&wish.flag) != wish.on {
                            wishes.push(Wish::Flag(wish));
                        }
                    } else {
                        seen[0] += 1;
                    }
                }
                3 | 4 if sent.is_none() => {
                    let next = store.claim(scope).unwrap();
                    assert_eq!(next.is_some(), !wishes.is_empty());
                    sent = next.map(|op| (op.id, wishes[0].clone()));
                }
                3 | 4 => {
                    let (sent, wish) = sent.take().unwrap();
                    wishes.remove(0);
                    if below(3) == 0 {
                        store.refuse(scope, sent, Refusal::Unconfirmed).unwrap();
                        seen[1] += usize::from(matches!(wish, Wish::Move(_)));
                    } else {
                        for mail in [&mut server, &mut stored] {
                            if let Wish::Move(_) = wish {
                                seen[2] += usize::from(mail.remove(wish.id()).is_some());
                            } else if let Some(flags) = mail.get_mut(wish.id()) {
                                apply(&wish, flags);
                            }
                        }
                        store.resolve(scope, sent).unwrap();
                    }
                }
                // Somebody else changes, deletes or brings back a message, which the next sync
                // reports.
                5 | 6 => match below(4) {
                    0 => drop(server.remove(id)),
                    n => {
                        let flags = server.entry(id.to_owned()).or_default();
                        change(id, [SEEN, STAR][below(2) as usize], n == 1).apply(flags);
                    }
                },
                7 => {
                    let base = store.checkpoint(scope).unwrap();
                    let envelope = Envelope::default();
                    let marks: Vec<_> = server.iter().map(|(id, f)| (id, marks(f))).collect();
                    let gone = stored.keys().filter(|id| !server.contains_key(*id));
                    let changes: Vec<_> = marks
                        .iter()
                        .map(|(id, marks)| match stored.contains_key(*id) {
                            true => Change::Mark { id, marks },
                            false => Change::Put {
                                id,
                                body: id,
                                envelope: &envelope,
                                marks,
                            },
                        })
                        .chain(gone.map(|id| Change::Delete { id }))
                        .collect();
                    store
                        .apply(&base, Page::Delta("s".into()), &changes)
                        .unwrap();
                    stored = server.clone();
                }
                8 => {
                    scan(&mut store, scope, &server);
                    stored = server.clone();
                    seen[3] +=
                        usize::from(unsent(&mut wishes, first, &|w| stored.contains_key(w.id())));
                }
                9 => {
                    let wish = Move {
                        id: id.into(),
                        to: Goal::Trash,
                    };
                    let asked = store.set_move(scope, &wish, Duration::ZERO).unwrap();
                    let on_its_way = sent.as_ref().is_some_and(|(_, w)| moved(w));
                    if stored.contains_key(id) && !on_its_way {
                        assert_eq!(asked, Asked::Stored);
                        unsent(&mut wishes, first, &|w| !moved(w));
                        wishes.push(Wish::Move(wish));
                    } else {
                        assert_eq!(asked, Asked::Gone);
                        seen[4] += usize::from(on_its_way);
                    }
                }
                _ => {
                    let taken = unsent(&mut wishes, first, &|w| !moved(w));
                    assert_eq!(store.take_back(scope, id), Ok(taken));
                    seen[5] += usize::from(taken);
                }
            }
            let mut expected = stored.clone();
            for wish in &wishes {
                match wish {
                    Wish::Move(wish) => drop(expected.remove(&wish.id)),
                    wish => drop(expected.get_mut(wish.id()).map(|flags| apply(wish, flags))),
                }
            }
            assert_eq!(shown(&mut reader), expected);
        }
        assert!(seen.iter().all(|n| *n > 0), "{seen:?}");
    }

    /// Drops wishes that were not sent. Returns whether there were any.
    fn unsent(wishes: &mut Vec<Wish>, sent: usize, keep: &dyn Fn(&Wish) -> bool) -> bool {
        let before = wishes.len();
        let mut rest = wishes.split_off(sent);
        rest.retain(keep);
        wishes.extend(rest);
        wishes.len() < before
    }

    fn apply(wish: &Wish, flags: &mut BTreeSet<String>) {
        match wish {
            Wish::Flag(change) => change.apply(flags),
            Wish::Move(_) => unreachable!(),
        }
    }
}
