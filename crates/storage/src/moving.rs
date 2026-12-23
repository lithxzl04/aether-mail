//! Archiving and deleting mail (ADR-0020), and taking it out of the trash or deleting it for good
//! (ADR-0021). A move waits
//! in its folder's queue like a changed flag. The lists that the message leaves do not show it
//! until the server has answered.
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
    /// Only from the trash or the archive.
    Inbox,
    /// Deleted for good. Only what is in the trash and in no other mailbox.
    Nowhere,
}

impl Goal {
    pub const ALL: [Self; 4] = [Self::Archive, Self::Trash, Self::Inbox, Self::Nowhere];

    /// The role of the mailbox, see [`crate::Place::role`]. No mailbox is [`Self::Nowhere`].
    pub fn role(self) -> &'static str {
        match self {
            Self::Archive => "archive",
            Self::Trash => "trash",
            Self::Inbox => "inbox",
            Self::Nowhere => "nowhere",
        }
    }

    /// Whether the move takes a message out of the mailbox with this role, or with none.
    pub fn leaves(self, role: Option<&str>) -> bool {
        match self {
            Self::Archive => matches!(role, Some("inbox" | "trash")),
            Self::Trash => role != Some("trash"),
            Self::Inbox => matches!(role, Some("archive" | "trash")),
            Self::Nowhere => true,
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

    /// Every move of a message.
    fn any(id: &str) -> [Vec<u8>; 4] {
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
    /// It is not there any more, is where it should go already, or cannot go there from here.
    Gone,
    /// The account has this many mailboxes for it, and not one.
    NoPlace(u32),
}

/// Whether a move of the message waits, sent or not.
pub(crate) fn leaving(tx: &Transaction, scope: Scope, id: &str) -> Result<bool> {
    let [archive, trash, inbox, nowhere] = Move::any(id);
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM intent WHERE account=? AND scope=? AND payload IN (?,?,?,?)
        AND state IN ('pending','uncertain','blocked'))",
        params![
            scope.account.to_be_bytes(),
            scope.id.to_be_bytes(),
            archive,
            trash,
            inbox,
            nowhere
        ],
        |r| r.get(0),
    )?)
}

/// The numbers of the messages that waiting moves take out of all of these mailboxes.
pub(crate) fn hidden(tx: &Transaction, listed: &BTreeSet<i64>) -> Result<BTreeSet<i64>> {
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
        if let Some(Wish::Move(wish)) = Wish::decode(row.get_ref(2)?.as_blob().unwrap_or_default())
            && let Some((message, _)) = find(tx, scope, &wish.id)?
            && !around(tx, scope, message)?
                .iter()
                .any(|place| listed.contains(&place.id) && !place.left(wish.to))
        {
            hidden.insert(message);
        }
    }
    Ok(hidden)
}

/// A mailbox that a message is in.
struct Around {
    id: i64,
    role: Option<String>,
    /// It is the whole folder, as with IMAP. With JMAP a folder has several mailboxes.
    whole: bool,
}

impl Around {
    fn left(&self, to: Goal) -> bool {
        self.whole || to.leaves(self.role.as_deref())
    }
}

fn around(tx: &Transaction, scope: Scope, message: i64) -> Result<Vec<Around>> {
    let mut stmt = tx.prepare(
        "SELECT b.id,b.role,b.remote='' FROM mailbox b JOIN message m ON m.local_id=?3
        WHERE b.account=?1 AND b.scope=?2 AND instr(' '||m.mailboxes||' ',' '||b.remote||' ')",
    )?;
    let (account, folder) = (scope.account.to_be_bytes(), scope.id.to_be_bytes());
    let places = stmt.query_map(params![account, folder, message], |r| {
        Ok(Around {
            id: r.get(0)?,
            role: r.get(1)?,
            whole: r.get(2)?,
        })
    })?;
    Ok(places.collect::<rusqlite::Result<_>>()?)
}

/// The server moved the message. Stores that at once, so it does not show up again before the
/// next sync.
pub(crate) fn arrived(tx: &Transaction, scope: Scope, message: i64, to: Goal) -> Result<()> {
    let whole = around(tx, scope, message)?.iter().any(|place| place.whole);
    if whole || to == Goal::Nowhere {
        // With IMAP it has another ID where it is now.
        tx.execute("DELETE FROM message WHERE local_id=?", [message])?;
        return Ok(());
    }
    let names = tx.query_row(
        "SELECT mailboxes FROM message WHERE local_id=?",
        [message],
        |r| r.get(0),
    )?;
    let mut mailboxes = split(names);
    let mut known = tx.prepare("SELECT remote,role FROM mailbox WHERE account=? AND scope=?")?;
    let key = [scope.account.to_be_bytes(), scope.id.to_be_bytes()];
    let known = known.query_map(key, |r| Ok((r.get(0)?, r.get(1)?)))?;
    for (remote, role) in known.collect::<rusqlite::Result<Vec<(String, Option<String>)>>>()? {
        if role.as_deref() == Some(to.role()) {
            mailboxes.insert(remote);
        } else if to.leaves(role.as_deref()) {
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
        let clear = match wish.to {
            // A missing one is created when the move is sent.
            Goal::Archive => places <= 1,
            Goal::Trash | Goal::Inbox => places == 1,
            Goal::Nowhere => true,
        };
        if !clear {
            return Ok(Asked::NoPlace(places));
        }
        let Some((message, _)) = find(&tx, scope, &wish.id)? else {
            return Ok(Asked::Gone);
        };
        let around = around(&tx, scope, message)?;
        let is = |role| move |place: &Around| place.role.as_deref() == Some(role);
        // In a folder that has no name yet it is not known to be anywhere.
        let there = around.iter().any(is(wish.to.role()))
            && !around
                .iter()
                .any(|place| wish.to.leaves(place.role.as_deref()));
        let allowed = match wish.to {
            Goal::Archive | Goal::Trash => true,
            Goal::Inbox => around
                .iter()
                .any(|place| wish.to.leaves(place.role.as_deref())),
            // Every message has a mailbox. If one had none, `all` alone would let it be deleted.
            Goal::Nowhere => !around.is_empty() && around.iter().all(is("trash")),
        };
        if there || !allowed {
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
    let [archive, trash, inbox, nowhere] = Move::any(id);
    let removed = tx.execute(
        "DELETE FROM intent WHERE account=? AND scope=? AND state IN ('pending','blocked')
        AND payload IN (?,?,?,?)",
        params![
            scope.account.to_be_bytes(),
            scope.id.to_be_bytes(),
            archive,
            trash,
            inbox,
            nowhere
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
        // Only the trash and the archive have a way back to the inbox.
        let back = |id| to(Goal::Inbox, id);
        assert_eq!(store.set_move(scope, &back("b"), LATER), Ok(Asked::Gone));
        assert_eq!(store.set_move(bin, &back("c"), LATER), Ok(Asked::Stored));
        assert_eq!(store.take_back(bin, "c"), Ok(true));
        // And only in the trash can a message be deleted for good.
        let away = |id| to(Goal::Nowhere, id);
        assert_eq!(store.set_move(scope, &away("b"), LATER), Ok(Asked::Gone));
        assert_eq!(store.set_move(bin, &away("c"), LATER), Ok(Asked::Stored));
        assert_eq!(store.set_flag(bin, &change("c", "$seen", true)), Ok(false));
        assert_eq!(store.take_back(bin, "c"), Ok(true));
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
        let (_tmp, mut store, mut reader, _) = open();
        let roles = [("i", "inbox"), ("a", "archive"), ("t", "trash"), ("l", "")];
        let scope = places(&mut store, "account", &roles);
        // Where it is, whether the archive is known, where it goes, which lists still show it
        // until then, and where it is afterwards.
        for (from, archive, goal, meanwhile, expected) in [
            (
                &["i", "l"][..],
                "archive",
                Goal::Archive,
                "l",
                &["a", "l"][..],
            ),
            (&["i", "l"], "archive", Goal::Trash, "", &["t"]),
            // It was created just now, so the store does not know it yet.
            (&["i", "l"], "", Goal::Archive, "l", &["l"]),
            (&["t"], "archive", Goal::Inbox, "", &["i"]),
            (&["l", "t"], "archive", Goal::Inbox, "l", &["i", "l"]),
            (&["a", "l"], "archive", Goal::Inbox, "l", &["i", "l"]),
            (&["a", "i"], "archive", Goal::Inbox, "i", &["i"]),
            (&["t"], "archive", Goal::Archive, "", &["a"]),
            (&["l", "t"], "archive", Goal::Trash, "t", &["t"]),
            (&["t"], "archive", Goal::Nowhere, "", &[]),
        ] {
            places(&mut store, "account", &[("a", archive)]);
            let marks = Marks {
                mailboxes: from.iter().map(|&name| name.to_owned()).collect(),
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
            // The numbers follow the order in which they were named.
            let listed = reader.mailboxes().unwrap();
            for (place, (remote, _)) in listed.iter().zip(roles) {
                let shows = !reader.order(&[place.id], None, 9).unwrap().0.is_empty();
                assert_eq!(shows, meanwhile == remote, "{from:?} {goal:?} {remote}");
            }
            let all: Vec<_> = listed.iter().map(|place| place.id).collect();
            let shows = !reader.order(&all, None, 9).unwrap().0.is_empty();
            assert_eq!(shows, !meanwhile.is_empty(), "{from:?} {goal:?}");
            let sent = store.claim(scope).unwrap().unwrap().id;
            store.resolve(scope, sent).unwrap();
            let left = store.marks(scope, "m").unwrap();
            assert_eq!(left.is_none(), expected.is_empty());
            let left = left.unwrap_or_default().mailboxes;
            assert_eq!(Vec::from_iter(&left), expected, "{from:?} {goal:?}");
        }
        // Already there, or not allowed from there.
        for (at, goal) in [
            (&["i"][..], Goal::Nowhere),
            (&["l", "t"], Goal::Nowhere),
            (&[], Goal::Nowhere),
            (&["a", "l"], Goal::Archive),
            (&["t"], Goal::Trash),
            (&["i", "l"], Goal::Inbox),
            (&["l"], Goal::Inbox),
        ] {
            let marks = Marks {
                mailboxes: at.iter().map(|&name| name.to_owned()).collect(),
                ..Marks::default()
            };
            let base = store.checkpoint(scope).unwrap();
            let mark = Change::Put {
                id: "m",
                body: "text",
                envelope: &Envelope::default(),
                marks: &marks,
            };
            store
                .apply(&base, Page::Delta("s".into()), &[mark])
                .unwrap();
            let asked = store.set_move(scope, &to(goal, "m"), Duration::ZERO);
            assert_eq!(asked, Ok(Asked::Gone), "{at:?} {goal:?}");
        }
    }

    #[test]
    fn only_known_moves_are_read_from_the_queue() {
        for goal in Goal::ALL {
            let wish = to(goal, "42/7 x");
            assert_eq!(Wish::decode(&wish.encode()), Some(Wish::Move(wish)));
        }
        for nonsense in [
            ">", ">trash", ">trash ", ">sent a", ">Trash a", "> a", "trash a",
        ] {
            assert_eq!(Wish::decode(nonsense.as_bytes()), None, "{nonsense}");
        }
        // An older version finds no change in it and refuses it.
        assert_eq!(Mutation::decode(&to(Goal::Trash, "a").encode()), None);
    }
}
