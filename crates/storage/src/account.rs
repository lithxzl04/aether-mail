//! Mail accounts, their servers and secrets, inside the encrypted profile (ADR-0008, ADR-0011).
use crate::{Error, Result, Store, outbox::valid_address, profile::delete_copies, sync::millis};
use rusqlite::{Connection, OptionalExtension, params};
use std::time::Duration;
use zeroize::Zeroizing;

/// Not `Debug`, because it holds the secret.
pub struct Account {
    /// Identifies the account to the user, in any letter case.
    pub address: String,
    /// The password for all of its servers, or an access token.
    pub secret: Zeroizing<String>,
    /// `secret` is an access token. For JMAP only: the tokens that IMAP and SMTP take expire,
    /// and nothing renews one yet.
    pub token: bool,
    pub servers: Servers,
}

pub enum Servers {
    /// Only sends.
    Smtp(Server),
    Imap {
        imap: Server,
        smtp: Server,
    },
    /// Syncs and sends.
    Jmap(Server),
}

pub struct Server {
    pub host: String,
    pub port: u16,
    /// TLS after STARTTLS instead of from the first byte, for SMTP only. Neither kind allows
    /// plaintext.
    pub starttls: bool,
    /// Can differ between the servers of one account, as at iCloud.
    pub user: String,
}

impl Servers {
    /// Each server with its protocol's name in the schema.
    fn named(&self) -> Vec<(&'static str, &Server)> {
        match self {
            Self::Smtp(smtp) => vec![("smtp", smtp)],
            Self::Imap { imap, smtp } => vec![("imap", imap), ("smtp", smtp)],
            Self::Jmap(jmap) => vec![("jmap", jmap)],
        }
    }
}

/// AUTH PLAIN separates its fields with NUL, and no server needs other control characters.
pub(crate) fn valid_login(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 4096 && !text.chars().any(char::is_control)
}

fn valid_host(host: &str) -> bool {
    host.len() <= 253
        && host.starts_with(|c: char| c.is_ascii_alphanumeric())
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}

impl Account {
    /// Whether a profile takes it, unless its address has an account already.
    pub fn is_valid(&self) -> bool {
        let valid = |(protocol, server): &(&str, &Server)| {
            valid_host(&server.host)
                && server.port != 0
                && valid_login(&server.user)
                && (!server.starttls || *protocol == "smtp")
        };
        valid_address(&self.address)
            && valid_login(&self.secret)
            && (!self.token || matches!(self.servers, Servers::Jmap(_)))
            && self.servers.named().iter().all(valid)
    }
}

/// An account as the sender of mail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sender {
    pub account: u64,
    pub address: String,
    /// The name that recipients see, or empty.
    pub name: String,
    /// Whether Aether files sent mail in the account's Sent folder itself. `None` if it cannot,
    /// because the account has no IMAP.
    pub copies: Option<bool>,
}

/// Whether the provider files what its SMTP server sends, so that a second copy would be one too
/// many (V6). The user can say otherwise.
fn files_itself(smtp: &str) -> bool {
    let smtp = smtp.to_ascii_lowercase();
    let providers = [
        "gmail.com",
        "googlemail.com",
        "office365.com",
        "outlook.com",
    ];
    providers.iter().any(|provider| {
        let rest = smtp.strip_suffix(provider);
        rest.is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    })
}

/// Every account, oldest first.
pub(crate) fn senders(db: &Connection) -> Result<Vec<Sender>> {
    let mut stmt = db.prepare(
        "SELECT a.id,a.address,a.name,a.copies,s.host FROM account a
        LEFT JOIN server i ON i.account=a.id AND i.protocol='imap'
        LEFT JOIN server s ON s.account=i.account AND s.protocol='smtp' ORDER BY a.id",
    )?;
    let senders = stmt.query_map([], |r| {
        let (chosen, smtp): (Option<bool>, Option<String>) = (r.get(3)?, r.get(4)?);
        Ok(Sender {
            account: r.get::<_, i64>(0)? as u64,
            address: r.get(1)?,
            name: r.get(2)?,
            copies: smtp.map(|smtp| chosen.unwrap_or(!files_itself(&smtp))),
        })
    })?;
    Ok(senders.collect::<rusqlite::Result<_>>()?)
}

impl Store {
    pub fn senders(&self) -> Result<Vec<Sender>> {
        senders(&self.db)
    }

    /// Changes how an account sends. `None` leaves a value as it is. False if there is no such
    /// account.
    pub fn set_sender(
        &mut self,
        account: u64,
        name: Option<&str>,
        copies: Option<bool>,
    ) -> Result<bool> {
        if name.is_some_and(|name| name.len() > 256 || name.chars().any(char::is_control)) {
            return Err(Error::InvalidInput);
        }
        let changed = self.db.execute(
            "UPDATE account SET name=coalesce(?,name),copies=coalesce(?,copies) WHERE id=?",
            params![name, copies, account as i64],
        )?;
        Ok(changed > 0)
    }

    /// Returns the account's id. Conflict if the address already has an account.
    pub fn add_account(&mut self, account: &Account) -> Result<u64> {
        if !account.is_valid() {
            return Err(Error::InvalidInput);
        }
        let tx = self.db.transaction()?;
        let id: i64 = tx
            .query_row(
                "INSERT INTO account(address,secret,token) VALUES(?,?,?)
                ON CONFLICT DO NOTHING RETURNING id",
                params![account.address, account.secret.as_str(), account.token],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::Conflict)?;
        for (protocol, server) in account.servers.named() {
            tx.execute(
                "INSERT INTO server(account,protocol,host,port,starttls,user) VALUES(?,?,?,?,?,?)",
                params![
                    id,
                    protocol,
                    server.host,
                    server.port,
                    server.starttls,
                    server.user
                ],
            )?;
        }
        tx.commit()?;
        Ok(id as u64)
    }

    /// Every account with its id, oldest first.
    pub fn accounts(&self) -> Result<Vec<(u64, Account)>> {
        let mut find = self
            .db
            .prepare("SELECT host,port,starttls,user FROM server WHERE account=? AND protocol=?")?;
        let mut stmt = self
            .db
            .prepare("SELECT id,address,secret,token FROM account ORDER BY id")?;
        let mut rows = stmt.query([])?;
        let mut accounts = Vec::new();
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let mut server = |protocol| {
                let read = |r: &rusqlite::Row<'_>| {
                    Ok(Server {
                        host: r.get(0)?,
                        port: r.get(1)?,
                        starttls: r.get(2)?,
                        user: r.get(3)?,
                    })
                };
                find.query_row(params![id, protocol], read).optional()
            };
            let servers = match (server("imap")?, server("smtp")?, server("jmap")?) {
                (None, Some(smtp), None) => Servers::Smtp(smtp),
                (Some(imap), Some(smtp), None) => Servers::Imap { imap, smtp },
                (None, None, Some(jmap)) => Servers::Jmap(jmap),
                _ => return Err(rusqlite::Error::InvalidQuery.into()),
            };
            let account = Account {
                address: row.get(1)?,
                secret: Zeroizing::new(row.get(2)?),
                token: row.get(3)?,
                servers,
            };
            accounts.push((id as u64, account));
        }
        Ok(accounts)
    }

    /// Replaces a password with a password, or a token with a token. False if the address has
    /// no account. A migration's copy still has the old one, so it goes too, or nothing changes.
    pub fn set_secret(&mut self, address: &str, secret: &str) -> Result<bool> {
        if !valid_login(secret) {
            return Err(Error::InvalidInput);
        }
        let tx = self.db.transaction()?;
        let changed = tx.execute(
            "UPDATE account SET secret=? WHERE address=?",
            [secret, address],
        )?;
        if changed > 0 {
            delete_copies(&self.dir)?;
        }
        tx.commit()?;
        Ok(changed > 0)
    }

    /// Replaces the saved pause with one that starts now. `None` clears it. `now` is the time
    /// since 1970. Two replies can overlap, so the caller keeps the longer pause.
    pub fn set_pause(
        &mut self,
        account: u64,
        pause: Option<Duration>,
        now: Duration,
    ) -> Result<()> {
        let key = account.to_be_bytes();
        match pause.map(millis) {
            None => self
                .db
                .execute("DELETE FROM pause WHERE account=?", [key])?,
            Some(wait) => self.db.execute(
                "INSERT OR REPLACE INTO pause(account,wait,until) VALUES(?,?,?)",
                params![key, wait, wait.saturating_add(millis(now))],
            )?,
        };
        Ok(())
    }

    /// What is left of the saved pause, zero once it is over. Never more than the server asked
    /// for, even if the clock was set back since.
    pub fn pause(&self, account: u64, now: Duration) -> Result<Option<Duration>> {
        let find = "SELECT min(wait,max(until-?,0)) FROM pause WHERE account=?";
        let key = account.to_be_bytes();
        let left: Option<i64> = self
            .db
            .query_row(find, params![millis(now), key], |r| r.get(0))
            .optional()?;
        Ok(left.map(|left| Duration::from_millis(left as u64)))
    }

    /// Deletes the account, its secret, its drafts, its synced mail with any change not yet sent,
    /// and the record of what it sent. Conflict while a message still has a recipient without a final
    /// state. False if there is no such account. A migration's copy goes too, or nothing changes.
    // shortcut: one transaction, 32 s for 10,000 messages of 8 KiB (T31). Delete in turns, like
    // the cleanup, if that gets in the way.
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
        crate::draft::remove(&tx, key)?;
        for table in ["submission_chunk", "submission_recipient"] {
            let delete = format!(
                "DELETE FROM {table} WHERE submission IN (SELECT seq FROM submission WHERE account=?)"
            );
            tx.execute(&delete, [key])?;
        }
        if tx.execute("DELETE FROM message WHERE account=?", [key])? > 0 {
            // Deleting only marks words as gone in the search index. This rewrites it without
            // them.
            tx.execute("INSERT INTO search(search) VALUES('optimize')", [])?;
            tx.execute(
                "INSERT INTO search_text(search_text) VALUES('optimize')",
                [],
            )?;
        }
        for table in ["mailbox", "scope", "intent", "submission", "pause"] {
            tx.execute(&format!("DELETE FROM {table} WHERE account=?"), [key])?;
        }
        tx.execute("DELETE FROM account WHERE id=?", [id])?;
        delete_copies(&self.dir)?;
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attachment, Change, Envelope, Marks, Operation, Outgoing, Page, Resolution, Text};

    fn server(host: &str) -> Server {
        Server {
            host: host.into(),
            port: 587,
            starttls: false,
            user: "synthetic user".into(),
        }
    }

    fn account(address: &str) -> Account {
        Account {
            address: address.into(),
            secret: Zeroizing::new("synthetic password".into()),
            token: false,
            servers: Servers::Smtp(Server {
                starttls: true,
                ..server("smtp.example.test")
            }),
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
        assert_eq!(db.set_secret("B@example.test", "changed"), Ok(true));
        assert_eq!(db.set_secret("c@example.test", "changed"), Ok(false));
        assert_eq!(
            db.set_secret("b@example.test", "nul\0"),
            Err(Error::InvalidInput)
        );
        drop(db);

        let mut db = Store::unlock(&dir, "synthetic pass").unwrap();
        let stored = db.accounts().unwrap();
        let passwords = stored.iter().map(|(id, a)| (*id, a.secret.as_str()));
        let expected = [(3, "synthetic password"), (4, "changed")];
        assert_eq!(passwords.collect::<Vec<_>>(), expected);
        assert_eq!(stored[0].1.address, "a@example.test");

        assert_eq!(db.remove_account("b@example.test"), Ok(true));
        assert_eq!(db.remove_account("b@example.test"), Ok(false));
        assert_eq!(rows(&db, "server"), 1);
        assert_eq!(db.add_account(&account("b@example.test")), Ok(5));
    }

    #[test]
    fn each_kind_of_account_keeps_its_servers() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let _key = Store::create(&dir, "synthetic pass").unwrap();
        let mut db = Store::unlock(&dir, "synthetic pass").unwrap();
        let imap = Server {
            user: "short name".into(),
            ..server("imap.example.test")
        };
        let jmap = Account {
            token: true,
            servers: Servers::Jmap(server("jmap.example.test")),
            ..account("jmap@example.test")
        };
        let both = Account {
            servers: Servers::Imap {
                imap,
                smtp: Server {
                    starttls: true,
                    ..server("smtp.example.test")
                },
            },
            ..account("imap@example.test")
        };
        for account in [&account("smtp@example.test"), &both, &jmap] {
            db.add_account(account).unwrap();
        }
        let stored = db.accounts().unwrap().into_iter().map(|(_, account)| {
            let servers = account.servers.named().into_iter();
            let servers = servers.map(|(protocol, s)| {
                format!("{protocol} {}:{} {} {}", s.host, s.port, s.starttls, s.user)
            });
            (account.token, servers.collect::<Vec<_>>())
        });
        let smtp = "smtp smtp.example.test:587 true synthetic user".to_owned();
        let expected = [
            (false, vec![smtp.clone()]),
            (
                false,
                vec!["imap imap.example.test:587 false short name".into(), smtp],
            ),
            (
                true,
                vec!["jmap jmap.example.test:587 false synthetic user".into()],
            ),
        ];
        assert_eq!(stored.collect::<Vec<_>>(), expected);

        // A set that no kind has must not be read as another kind.
        db.db
            .execute("DELETE FROM server WHERE protocol='smtp'", [])
            .unwrap();
        assert!(db.accounts().is_err());
    }

    #[test]
    fn removal_takes_synced_mail_and_its_words_but_only_its_own() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let _key = Store::create(&dir, "synthetic pass").unwrap();
        let mut db = Store::unlock(&dir, "synthetic pass").unwrap();
        for (address, word) in [
            ("a@example.test", "xylophone"),
            ("b@example.test", "quartz"),
        ] {
            let id = db.add_account(&account(address)).unwrap();
            let scope = db.bind(id, "INBOX").unwrap();
            let base = db.checkpoint(scope).unwrap();
            let put = Change::Put {
                id: "1",
                body: word,
                envelope: &Envelope::default(),
                marks: &Marks::default(),
            };
            db.apply(&base, Page::Complete("done".into()), &[put])
                .unwrap();
            let text = Text {
                body: format!("{word}text"),
                html: Some("<p>".into()),
                cut: false,
                attachments: vec![Attachment {
                    name: "a".into(),
                    kind: "b/c".into(),
                    size: Some(1),
                }],
                origin: Default::default(),
            };
            let now = Duration::from_secs(1);
            db.keep_text(scope, "1", Some(&text), now, true).unwrap();
            let change = Operation {
                id: [1; 16],
                payload: b"synthetic".to_vec(),
            };
            let base = db.checkpoint(scope).unwrap();
            db.enqueue(&base, &change).unwrap();
        }
        // Words in the index's own storage, not what a search returns.
        let indexed = |db: &Store, word: &str| -> bool {
            let found = ["search", "search_text"].map(|index| -> bool {
                let find = format!(
                    "SELECT EXISTS(SELECT 1 FROM {index}_data WHERE instr(block,CAST(? AS BLOB)))"
                );
                db.db.query_row(&find, [word], |r| r.get(0)).unwrap()
            });
            assert_eq!(found[0], found[1], "{word}");
            found[0]
        };
        assert!(indexed(&db, "xylophone") && indexed(&db, "quartz"));
        assert_eq!(db.remove_account("a@example.test"), Ok(true));
        assert!(!indexed(&db, "xylophone") && indexed(&db, "quartz"));
        for table in [
            "account",
            "server",
            "scope",
            "message",
            "message_text",
            "content",
            "content_html",
            "attachment",
            "mailbox",
            "placed",
            "intent",
        ] {
            assert_eq!(rows(&db, table), 1, "{table}");
        }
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
    fn a_pause_ends_on_the_clock_and_never_grows() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let _key = Store::create(&dir, "synthetic pass").unwrap();
        let mut db = Store::unlock(&dir, "synthetic pass").unwrap();
        let id = db.add_account(&account("a@example.test")).unwrap();
        let at = Duration::from_secs;
        assert_eq!(db.pause(id, at(1000)), Ok(None));
        db.set_pause(id, Some(at(60)), at(1000)).unwrap();
        db.set_pause(1, Some(Duration::MAX), at(1000)).unwrap();
        drop(db);
        let mut db = Store::unlock(&dir, "synthetic pass").unwrap();
        // The last one is a clock that was set back.
        for (now, left) in [(1000, 60), (1045, 15), (1060, 0), (9000, 0), (10, 60)] {
            assert_eq!(db.pause(id, at(now)), Ok(Some(at(left))), "{now}");
        }
        db.set_pause(id, Some(Duration::from_nanos(1)), at(0))
            .unwrap();
        assert_eq!(db.pause(id, at(0)), Ok(Some(Duration::from_millis(1))));
        assert!(db.pause(1, at(1000)).unwrap() > Some(at(u64::from(u32::MAX))));
        db.set_pause(1, None, at(1000)).unwrap();
        assert_eq!(db.pause(1, at(1000)), Ok(None));
        assert_eq!(db.remove_account("a@example.test"), Ok(true));
        assert_eq!(rows(&db, "pause"), 0);
    }

    #[test]
    fn values_that_could_break_the_protocol_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        let _key = Store::create(&dir, "synthetic pass").unwrap();
        let mut db = Store::unlock(&dir, "synthetic pass").unwrap();
        fn smtp(account: &mut Account) -> &mut Server {
            let Servers::Smtp(server) = &mut account.servers else {
                unreachable!()
            };
            server
        }
        let bad: [fn(&mut Account); 11] = [
            |a| a.address.clear(),
            |a| a.address = "a@example.test\r\nRCPT".into(),
            |a| smtp(a).host.clear(),
            |a| smtp(a).host = "smtp.example.test:25".into(),
            |a| smtp(a).host = "-smtp".into(),
            |a| smtp(a).port = 0,
            |a| smtp(a).user = "me\0you".into(),
            |a| a.secret = Zeroizing::new(" ".into()),
            |a| a.secret = Zeroizing::new("two\nlines".into()),
            |a| a.token = true,
            |a| {
                a.servers = Servers::Jmap(Server {
                    starttls: true,
                    ..server("jmap.example.test")
                });
            },
        ];
        for (case, change) in bad.iter().enumerate() {
            let mut account = account("a@example.test");
            change(&mut account);
            assert_eq!(db.add_account(&account), Err(Error::InvalidInput), "{case}");
        }
        assert!(db.accounts().unwrap().is_empty());
    }
}
