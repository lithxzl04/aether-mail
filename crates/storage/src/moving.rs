//! Archiving and deleting mail (ADR-0020). A move waits in its folder's queue like a changed flag.
//! Lists leave the message out until the server has answered.
use crate::{
    Error, Mutation, Result, Store,
    flag::{find, queue},
    sync::split,
};
use aether_core::Scope;
use rusqlite::{Transaction, params};
use std::{collections::BTreeSet, time::Duration};

/// Where a message can go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goal {
    Archive,
    Trash,
}

impl Goal {
    pub const ALL: [Self; 2] = [Self::Archive, Self::Trash];

    /// The role of the mailbox, see [`crate::Place::role`].
    pub fn role(self) -> &'static str {
        match self {
            Self::Archive => "archive",
            Self::Trash => "trash",
        }
    }
}

/// Doing it again once it has ended changes nothing. While it runs, that can make a second copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Move {
    /// The message, as the adapter names it.
    pub id: String,
    pub to: Goal,
}

impl Move {
    /// The stored form is `>role id`.
    fn encode(&self) -> Vec<u8> {
        format!(">{} {}", self.to.role(), self.id).into_bytes()
    }

    /// Both moves of a message.
    fn either(id: &str) -> [Vec<u8>; 2] {
        Goal::ALL.map(|to| Self { id: id.into(), to }.encode())
    }
}

/// Anything that waits in the queue of a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wish {
    Flag(Mutation),
    Move(Move),
}

impl Wish {
    /// `None` for anything that this version does not know.
    pub fn decode(payload: &[u8]) -> Option<Self> {
        let Some(rest) = payload.strip_prefix(b">") else {
            return Mutation::decode(payload).map(Self::Flag);
        };
        let (role, id) = std::str::from_utf8(rest).ok()?.split_once(' ')?;
        let to = Goal::ALL.into_iter().find(|goal| goal.role() == role)?;
        let id = id.to_owned();
        (!id.is_empty()).then_some(Self::Move(Move { id, to }))
    }

    pub fn id(&self) -> &str {
        match self {
            Self::Flag(change) => &change.id,
            Self::Move(wish) => &wish.id,
        }
    }
}

/// What became of a request to move a message.
#[derive(Debug, PartialEq, Eq)]
pub enum Asked {
    Stored,
    /// It is not there any more, or is where it should go already.
    Gone,
    /// The account has this many mailboxes for it, and not one.
    NoPlace(u32),
}

/// Whether a move of the message waits, sent or not.
pub(crate) fn leaving(tx: &Transaction, scope: Scope, id: &str) -> Result<bool> {
    let [archive, trash] = Move::either(id);
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM intent WHERE account=? AND scope=? AND payload IN (?,?)
        AND state IN ('pending','uncertain','blocked'))",
        params![
            scope.account.to_be_bytes(),
            scope.id.to_be_bytes(),
            archive,
            trash
        ],
        |r| r.get(0),
    )?)
}

/// The numbers of the messages that a waiting move takes out of the lists.
// shortcut: also out of the other mailboxes that an archived JMAP message stays in, until the
// server has answered. Look at the mailbox once the window can show more than the inbox.
pub(crate) fn hidden(tx: &Transaction) -> Result<BTreeSet<i64>> {
    let mut queue = tx.prepare(
        "SELECT account,scope,payload FROM intent
        WHERE state IN ('pending','uncertain','blocked') AND substr(payload,1,1)=X'3E'",
    )?;
    let mut rows = queue.query([])?;
    let mut hidden = BTreeSet::new();
    while let Some(row) = rows.next()? {
        let scope = Scope {
            account: u64::from_be_bytes(row.get(0)?),
            id: u64::from_be_bytes(row.get(1)?),
        };
        if let Some(wish) = Wish::decode(row.get_ref(2)?.as_blob().unwrap_or_default()) {
            hidden.extend(find(tx, scope, wish.id())?.map(|(message, _)| message));
        }
    }
    Ok(hidden)
}

/// The server moved the message. Stores that at once, so it does not show up again before the
/// next sync.
pub(crate) fn arrived(tx: &Transaction, scope: Scope, message: i64, to: Goal) -> Result<()> {
    let key = [scope.account.to_be_bytes(), scope.id.to_be_bytes()];
    if own(tx, scope)?.is_some() {
        // It has another ID where it is now.
        tx.execute("DELETE FROM message WHERE local_id=?", [message])?;
        return Ok(());
    }
    let names = tx.query_row(
        "SELECT mailboxes FROM message WHERE local_id=?",
        [message],
        |r| r.get(0),
    )?;
    let mut mailboxes = split(names);
    if to == Goal::Trash {
        mailboxes.clear();
    }
    let mut known = tx.prepare(
        "SELECT remote,role FROM mailbox WHERE account=? AND scope=? AND role IS NOT NULL",
    )?;
    let known = known.query_map(key, |r| Ok((r.get(0)?, r.get(1)?)))?;
    for (remote, role) in known.collect::<rusqlite::Result<Vec<(String, String)>>>()? {
        if role == to.role() {
            mailboxes.insert(remote);
        } else if role == "inbox" {
            mailboxes.remove(&remote);
        }
    }
    let mailboxes: Vec<_> = mailboxes.into_iter().collect();
    tx.execute(
        "UPDATE message SET mailboxes=? WHERE local_id=?",
        params![mailboxes.join(" "), message],
    )?;
    Ok(())
}

/// The role of the mailbox that is the whole folder, as with IMAP. `None` if the folder has
/// several mailboxes, as with JMAP.
fn own(tx: &Transaction, scope: Scope) -> Result<Option<Option<String>>> {
    let mut stmt =
        tx.prepare("SELECT role FROM mailbox WHERE account=? AND scope=? AND remote=''")?;
    let key = [scope.account.to_be_bytes(), scope.id.to_be_bytes()];
    let mut rows = stmt.query(key)?;
    let row = rows.next()?;
    Ok(row.map(|r| r.get(0)).transpose()?)
}

impl Store {
    /// Queues a move, which must not be sent before `not_before`, counted from 1970. Replaces one
    /// that has not been sent.
    pub fn set_move(&mut self, scope: Scope, wish: &Move, not_before: Duration) -> Result<Asked> {
        if wish.id.is_empty() {
            return Err(Error::InvalidInput);
        }
        let tx = self.db.transaction()?;
        let places: u32 = tx.query_row(
            "SELECT count(*) FROM mailbox WHERE account=? AND role=?",
            params![scope.account.to_be_bytes(), wish.to.role()],
            |r| r.get(0),
        )?;
        // A missing archive is created when the move is sent.
        if places > 1 || (places == 0 && wish.to == Goal::Trash) {
            return Ok(Asked::NoPlace(places));
        }
        let there = own(&tx, scope)?.flatten().as_deref() == Some(wish.to.role());
        if there || find(&tx, scope, &wish.id)?.is_none() {
            return Ok(Asked::Gone);
        }
        withdraw(&tx, scope, &wish.id)?;
        // What is left was sent already, so the message may be somewhere else.
        if leaving(&tx, scope, &wish.id)? {
            return Ok(Asked::Gone);
        }
        queue(&tx, scope, &wish.encode(), not_before)?;
        tx.commit()?;
        Ok(Asked::Stored)
    }

    /// Takes back a move. False if it was sent already, or there is none.
    pub fn take_back(&mut self, scope: Scope, id: &str) -> Result<bool> {
        let tx = self.db.transaction()?;
        let withdrawn = withdraw(&tx, scope, id)?;
        tx.commit()?;
        Ok(withdrawn)
    }
}

/// Removes the moves of a message that were not sent.
fn withdraw(tx: &Transaction, scope: Scope, id: &str) -> Result<bool> {
    let [archive, trash] = Move::either(id);
    let removed = tx.execute(
        "DELETE FROM intent WHERE account=? AND scope=? AND state IN ('pending','blocked')
        AND payload IN (?,?)",
        params![
            scope.account.to_be_bytes(),
            scope.id.to_be_bytes(),
            archive,
            trash
        ],
    )?;
    Ok(removed > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Change, Envelope, Marks, OperationState, Page, Refusal,
        flag::tests::{change, mail, open, places, scan, shown},
    };

    const LATER: Duration = Duration::from_secs(1_800_000_000);

    fn to(to: Goal, id: &str) -> Move {
        Move { id: id.into(), to }
    }

    fn head(store: &Store, scope: Scope) -> Option<(Wish, OperationState)> {
        let head = store.outstanding(scope).unwrap()?;
        Some((Wish::decode(&head.0.payload).unwrap(), head.1))
    }

    #[test]
    fn a_move_hides_the_message_until_it_is_taken_back_or_answered() {
        use Goal::{Archive, Trash};
        let (_tmp, mut store, mut reader, scope) = open();
        let (all, without) = (mail(&[("a", &[]), ("b", &[])]), mail(&[("b", &[])]));
        scan(&mut store, scope, &all);
        places(&mut store, "INBOX", &[("", "inbox")]);
        let (archive, trash) = (to(Archive, "a"), to(Trash, "a"));
        let nowhere = store.set_move(scope, &trash, LATER).unwrap();
        assert_eq!(nowhere, Asked::NoPlace(0));
        assert_eq!(head(&store, scope), None);
        places(&mut store, "Trash", &[("", "trash")]);

        // There is no archive, but it can be created.
        assert_eq!(store.set_move(scope, &archive, LATER), Ok(Asked::Stored));
        assert_eq!(shown(&mut reader), without);
        assert_eq!(
            store.set_flag(scope, &change("a", "$seen", true)),
            Ok(false)
        );
        // The last wish counts.
        assert_eq!(store.set_move(scope, &trash, LATER), Ok(Asked::Stored));
        let held = (Wish::Move(trash.clone()), OperationState::Held(LATER));
        assert_eq!(head(&store, scope), Some(held));
        assert_eq!(store.take_back(scope, "b"), Ok(false));
        assert_eq!(store.take_back(scope, "a"), Ok(true));
        assert_eq!(store.take_back(scope, "a"), Ok(false));
        assert_eq!(
            (head(&store, scope), shown(&mut reader)),
            (None, all.clone())
        );

        // Once it was sent, it cannot be taken back or replaced.
        store.set_move(scope, &trash, LATER).unwrap();
        let sent = store.claim(scope).unwrap().unwrap().id;
        assert_eq!(store.take_back(scope, "a"), Ok(false));
        assert_eq!(store.set_move(scope, &archive, LATER), Ok(Asked::Gone));
        assert_eq!(shown(&mut reader), without);
        // Unless it did not leave after all. Then it has waited long enough.
        store.release(scope, sent).unwrap();
        let next = (Wish::Move(trash.clone()), OperationState::Pending);
        assert_eq!(head(&store, scope), Some(next));
        store.claim(scope).unwrap();
        store.refuse(scope, sent, Refusal::Unconfirmed).unwrap();
        assert_eq!((reader.refused().unwrap().0, shown(&mut reader)), (1, all));

        store.set_move(scope, &trash, LATER).unwrap();
        let sent = store.claim(scope).unwrap().unwrap().id;
        store.resolve(scope, sent).unwrap();
        assert_eq!(shown(&mut reader), without);
        assert_eq!(store.set_move(scope, &trash, LATER), Ok(Asked::Gone));
        // The next sync may report it too.
        let base = store.checkpoint(scope).unwrap();
        let gone = [Change::Delete { id: "a" }];
        store.apply(&base, Page::Delta("s".into()), &gone).unwrap();
        assert_eq!(shown(&mut reader), without);

        assert!(store.set_move(scope, &to(Trash, ""), LATER).is_err());
        let bin = places(&mut store, "Trash", &[("", "trash")]);
        scan(&mut store, bin, &mail(&[("c", &[])]));
        assert_eq!(store.set_move(bin, &to(Trash, "c"), LATER), Ok(Asked::Gone));
        places(&mut store, "Bin", &[("", "trash")]);
        let two = store.set_move(scope, &to(Trash, "b"), LATER).unwrap();
        assert_eq!(two, Asked::NoPlace(2));
    }

    #[test]
    fn a_move_survives_a_new_scan_and_is_done_if_the_message_left() {
        let (_tmp, mut store, mut reader, scope) = open();
        scan(&mut store, scope, &mail(&[("a", &[]), ("b", &[])]));
        for id in ["a", "b"] {
            let asked = store.set_move(scope, &to(Goal::Archive, id), LATER);
            assert_eq!(asked, Ok(Asked::Stored));
        }
        scan(&mut store, scope, &mail(&[("b", &[]), ("c", &[])]));
        let next = Wish::Move(to(Goal::Archive, "b"));
        let held = (next, OperationState::Held(LATER));
        assert_eq!(head(&store, scope), Some(held));
        assert_eq!(shown(&mut reader), mail(&[("c", &[])]));
        assert_eq!(reader.refused().unwrap().0, 0);
    }

    /// With JMAP a message is in several mailboxes of one folder and keeps its ID.
    #[test]
    fn a_moved_message_keeps_only_the_mailboxes_that_the_move_leaves() {
        let (_tmp, mut store, _reader, _) = open();
        let roles = [("i", "inbox"), ("a", "archive"), ("t", "trash"), ("l", "")];
        let scope = places(&mut store, "account", &roles);
        for (goal, archive, expected) in [
            (Goal::Archive, "archive", &["a", "l"][..]),
            (Goal::Trash, "archive", &["t"]),
            // It was created just now, so the store does not know it yet.
            (Goal::Archive, "", &["l"]),
        ] {
            places(&mut store, "account", &[("a", archive)]);
            let marks = Marks {
                mailboxes: ["i", "l"].map(str::to_owned).into(),
                ..Marks::default()
            };
            let put = Change::Put {
                id: "m",
                body: "text",
                envelope: &Envelope::default(),
                marks: &marks,
            };
            let base = store.checkpoint(scope).unwrap();
            let page = match base.cursor() {
                None => Page::Complete("s".into()),
                Some(_) => Page::Delta("s".into()),
            };
            store.apply(&base, page, &[put]).unwrap();
            let asked = store.set_move(scope, &to(goal, "m"), Duration::ZERO);
            assert_eq!(asked, Ok(Asked::Stored));
            let sent = store.claim(scope).unwrap().unwrap().id;
            store.resolve(scope, sent).unwrap();
            let left = store.marks(scope, "m").unwrap().unwrap().mailboxes;
            assert_eq!(Vec::from_iter(&left), expected, "{goal:?}");
        }
    }

    #[test]
    fn only_known_moves_are_read_from_the_queue() {
        for goal in Goal::ALL {
            let wish = to(goal, "42/7 x");
            assert_eq!(Wish::decode(&wish.encode()), Some(Wish::Move(wish)));
        }
        for nonsense in [
            ">", ">trash", ">trash ", ">inbox a", ">Trash a", "> a", "trash a",
        ] {
            assert_eq!(Wish::decode(nonsense.as_bytes()), None, "{nonsense}");
        }
        // An older version finds no change in it and refuses it.
        assert_eq!(Mutation::decode(&to(Goal::Trash, "a").encode()), None);
    }
}
