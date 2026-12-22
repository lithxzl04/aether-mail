//! Mail accounts and their passwords, inside the encrypted profile (ADR-0008).
use crate::{Error, Result, Store, outbox::valid_address, sync::millis};
use rusqlite::{OptionalExtension, params};
use std::time::Duration;
use zeroize::Zeroizing;

/// Where an account sends mail and how it logs in. Not `Debug`, because it holds the password.
pub struct Account {
    /// Identifies the account to the user, in any letter case.
    pub address: String,
    pub host: String,
    pub port: u16,
    /// TLS after STARTTLS instead of from the first byte. Neither kind allows plaintext.
    pub starttls: bool,
    pub user: String,
    pub password: Zeroizing<String>,
}

/// How long a server asked a login to stay quiet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pause {
    /// What was left when it was saved. After a restart it is waited again in full, because
    /// no clock survives one (D22).
    For(Duration),
    /// The server's delay could not be read.
    Unreadable,
}

/// AUTH PLAIN separates its fields with NUL, and no server needs other control characters.
fn valid_login(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 4096 && !text.chars().any(char::is_control)
}

fn valid_host(host: &str) -> bool {
    host.len() <= 253
        && host.starts_with(|c: char| c.is_ascii_alphanumeric())
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}

impl Store {
    /// Returns the account's id. Conflict if the address already has an account.
    pub fn add_account(&mut self, account: &Account) -> Result<u64> {
        if !valid_address(&account.address)
            || !valid_host(&account.host)
            || account.port == 0
            || !valid_login(&account.user)
            || !valid_login(&account.password)
        {
            return Err(Error::InvalidInput);
        }
        self.db
            .query_row(
                "INSERT INTO account(address,host,port,starttls,user,password)
                VALUES(?,?,?,?,?,?) ON CONFLICT DO NOTHING RETURNING id",
                params![
                    account.address,
                    account.host,
                    account.port,
                    account.starttls,
                    account.user,
                    account.password.as_str()
                ],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .map(|id| id as u64)
            .ok_or(Error::Conflict)
    }

    /// Every account with its id, oldest first.
    pub fn accounts(&self) -> Result<Vec<(u64, Account)>> {
        let mut stmt = self.db.prepare(
            "SELECT id,address,host,port,starttls,user,password FROM account ORDER BY id",
        )?;
        let accounts = stmt.query_map([], |r| {
            let account = Account {
                address: r.get(1)?,
                host: r.get(2)?,
                port: r.get(3)?,
                starttls: r.get(4)?,
                user: r.get(5)?,
                password: Zeroizing::new(r.get(6)?),
            };
            Ok((r.get::<_, i64>(0)? as u64, account))
        })?;
        Ok(accounts.collect::<rusqlite::Result<_>>()?)
    }

    /// False if the address has no account.
    pub fn set_password(&mut self, address: &str, password: &str) -> Result<bool> {
        if !valid_login(password) {
            return Err(Error::InvalidInput);
        }
        let changed = self.db.execute(
            "UPDATE account SET password=? WHERE address=?",
            [password, address],
        )?;
        Ok(changed > 0)
    }

    /// Replaces the saved pause. `None` clears it. Two replies can overlap, so the caller keeps
    /// the longer pause: only it knows how much of the old one has passed.
    pub fn set_pause(&mut self, account: u64, pause: Option<Pause>) -> Result<()> {
        let key = account.to_be_bytes();
        let wait = match pause {
            None => {
                self.db
                    .execute("DELETE FROM pause WHERE account=?", [key])?;
                return Ok(());
            }
            Some(Pause::For(wait)) => Some(millis(wait)),
            Some(Pause::Unreadable) => None,
        };
        self.db.execute(
            "INSERT OR REPLACE INTO pause VALUES(?,?)",
            params![key, wait],
        )?;
        Ok(())
    }

    pub fn pause(&self, account: u64) -> Result<Option<Pause>> {
        let find = "SELECT wait FROM pause WHERE account=?";
        let wait: Option<Option<i64>> = self
            .db
            .query_row(find, [account.to_be_bytes()], |r| r.get(0))
            .optional()?;
        Ok(wait.map(|wait| {
            wait.map_or(Pause::Unreadable, |ms| {
                Pause::For(Duration::from_millis(ms as u64))
            })
        }))
    }

    /// Deletes the account, its password and the record of what it sent. Conflict while a
    /// message still has a recipient without a final state. False if there is no such account.
    // shortcut: only synthetic accounts have synced mail, so none is deleted here. Live
    // adapters (backlog I) must add it.
    pub fn remove_account(&mut self, address: &str) -> Result<bool> {
        let tx = self.db.transaction()?;
        let find = "SELECT id FROM account WHERE address=?";
        let id: Option<i64> = tx.query_row(find, [address], |r| r.get(0)).optional()?;
        let Some(id) = id else {
            return Ok(false);
        };
        let key = (id as u64).to_be_bytes();
        let unfinished: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM submission JOIN submission_recipient ON submission=seq
            WHERE account=? AND state IN ('queued','deferred','unknown'))",
            [key],
            |r| r.get(0),
        )?;
        if unfinished {
            return Err(Error::Conflict);
        }
        for table in ["submission_chunk", "submission_recipient"] {
            let delete = format!(
                "DELETE FROM {table} WHERE submission IN (SELECT seq FROM submission WHERE account=?)"
            );
            tx.execute(&delete, [key])?;
        }
        tx.execute("DELETE FROM submission WHERE account=?", [key])?;
        tx.execute("DELETE FROM pause WHERE account=?", [key])?;
        tx.execute("DELETE FROM account WHERE id=?", [id])?;
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Outgoing, Resolution};

    fn account(address: &str) -> Account {
        Account {
            address: address.into(),
            host: "smtp.example.test".into(),
            port: 587,
            starttls: true,
            user: "synthetic user".into(),
            password: Zeroizing::new("synthetic password".into()),
        }
    }

    fn rows(db: &Store, table: &str) -> i64 {
        let count = format!("SELECT count(*) FROM {table}");
        db.db.query_row(&count, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn accounts_survive_reopening_and_ids_are_never_reused() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let _key = Store::create(&dir, "synthetic pass").unwrap();
        let mut db = Store::unlock(&dir, "synthetic pass").unwrap();
        // SQLCipher overwrites deleted rows, so an old password does not stay in the file.
        let secure = |r: &rusqlite::Row<'_>| r.get::<_, i64>(0);
        assert_eq!(db.db.query_row("PRAGMA secure_delete", [], secure), Ok(1));

        assert_eq!(db.add_account(&account("a@example.test")), Ok(3));
        assert_eq!(db.add_account(&account("b@example.test")), Ok(4));
        let again = db.add_account(&account("A@Example.test"));
        assert_eq!(again, Err(Error::Conflict));
        assert_eq!(db.set_password("B@example.test", "changed"), Ok(true));
        assert_eq!(db.set_password("c@example.test", "changed"), Ok(false));
        assert_eq!(
            db.set_password("b@example.test", "nul\0"),
            Err(Error::InvalidInput)
        );
        drop(db);

        let mut db = Store::unlock(&dir, "synthetic pass").unwrap();
        let stored = db.accounts().unwrap();
        let passwords = stored.iter().map(|(id, a)| (*id, a.password.as_str()));
        let expected = [(3, "synthetic password"), (4, "changed")];
        assert_eq!(passwords.collect::<Vec<_>>(), expected);
        let (_, first) = &stored[0];
        assert_eq!(
            (
                &*first.address,
                &*first.host,
                first.port,
                first.starttls,
                &*first.user
            ),
            (
                "a@example.test",
                "smtp.example.test",
                587,
                true,
                "synthetic user"
            )
        );

        assert_eq!(db.remove_account("b@example.test"), Ok(true));
        assert_eq!(db.remove_account("b@example.test"), Ok(false));
        // The refused duplicate can leave a gap.
        assert!(db.add_account(&account("b@example.test")).unwrap() > 4);
    }

    #[test]
    fn removal_waits_for_unfinished_mail_and_takes_only_its_own() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let _key = Store::create(&dir, "synthetic pass").unwrap();
        let mut db = Store::unlock(&dir, "synthetic pass").unwrap();
        for address in ["a@example.test", "b@example.test"] {
            let id = db.add_account(&account(address)).unwrap();
            let out = Outgoing {
                id: [1; 16],
                sender: address,
                recipients: &["to@example.test"],
                message: b"synthetic",
            };
            db.queue(id, &out, 0).unwrap();
        }
        assert_eq!(db.remove_account("a@example.test"), Err(Error::Conflict));
        assert_eq!(db.accounts().unwrap().len(), 2);
        let to = ["to@example.test"];
        db.resolve_recipients(3, [1; 16], &to, Resolution::Cancel, 0)
            .unwrap();
        assert_eq!(db.remove_account("a@example.test"), Ok(true));
        assert!(db.outbox(3).unwrap().is_empty());
        assert_eq!(db.outbox(4).unwrap().len(), 1);
        for table in [
            "account",
            "submission",
            "submission_recipient",
            "submission_chunk",
        ] {
            assert_eq!(rows(&db, table), 1, "{table}");
        }
    }

    #[test]
    fn a_pause_survives_reopening_and_is_never_shortened() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let _key = Store::create(&dir, "synthetic pass").unwrap();
        let mut db = Store::unlock(&dir, "synthetic pass").unwrap();
        let id = db.add_account(&account("a@example.test")).unwrap();
        assert_eq!(db.pause(id), Ok(None));
        let longest = Pause::For(Duration::from_millis(i64::MAX as u64));
        for (set, stored) in [
            (
                Pause::For(Duration::from_nanos(1)),
                Pause::For(Duration::from_millis(1)),
            ),
            (Pause::For(Duration::MAX), longest),
            (Pause::Unreadable, Pause::Unreadable),
        ] {
            db.set_pause(id, Some(set)).unwrap();
            db.set_pause(1, Some(longest)).unwrap();
            drop(db);
            db = Store::unlock(&dir, "synthetic pass").unwrap();
            assert_eq!(db.pause(id), Ok(Some(stored)));
        }
        db.set_pause(1, None).unwrap();
        assert_eq!(db.pause(1), Ok(None));
        assert_eq!(db.pause(id), Ok(Some(Pause::Unreadable)));
        assert_eq!(db.remove_account("a@example.test"), Ok(true));
        assert_eq!(rows(&db, "pause"), 0);
    }

    #[test]
    fn values_that_could_break_the_protocol_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let _key = Store::create(&dir, "synthetic pass").unwrap();
        let mut db = Store::unlock(&dir, "synthetic pass").unwrap();
        let bad: [fn(&mut Account); 9] = [
            |a| a.address.clear(),
            |a| a.address = "a@example.test\r\nRCPT".into(),
            |a| a.host.clear(),
            |a| a.host = "smtp.example.test:25".into(),
            |a| a.host = "-smtp".into(),
            |a| a.port = 0,
            |a| a.user = "me\0you".into(),
            |a| a.password = Zeroizing::new(" ".into()),
            |a| a.password = Zeroizing::new("two\nlines".into()),
        ];
        for (case, change) in bad.iter().enumerate() {
            let mut account = account("a@example.test");
            change(&mut account);
            assert_eq!(db.add_account(&account), Err(Error::InvalidInput), "{case}");
        }
        assert!(db.accounts().unwrap().is_empty());
    }
}
