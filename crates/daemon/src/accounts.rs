//! Changes to the mail accounts of a profile. `aetherd account` makes them itself while the profile
//! is locked (ADR-0008), and the daemon for the window (ADR-0025). The daemon changes the calendars
//! in the same way (ADR-0034).
use crate::{calendar, secrets, unlock_error};
use aether_ipc::{ADD, ADD_CALENDAR, REMOVE, REMOVE_CALENDAR, invalid};
use aether_storage::{Account, Calendar, Error, Server, Servers, Store};
use std::{io, path::Path};
use zeroize::Zeroizing;

const USAGE: &str = "usage: aetherd account list
       aetherd account add ADDRESS HOST PORT tls|starttls [USER]
       aetherd account add ADDRESS imap HOST PORT smtp HOST PORT tls|starttls [IMAP_USER [SMTP_USER]]
       aetherd account add ADDRESS jmap HOST PORT password [USER]
       aetherd account add ADDRESS jmap HOST PORT token
       aetherd account password ADDRESS
       aetherd account remove ADDRESS
Pipe the passphrase through stdin. add and password read the account's password or token from a
second line. IMAP and JMAP always use TLS from the first byte. They are contacted only by
aetherd serve --sync.";

pub fn open(profile: &Path, pass: &str) -> io::Result<Store> {
    Store::unlock(profile, pass).map_err(|error| match error {
        Error::Busy => io::Error::other("profile in use, run aetherd lock first"),
        error => io::Error::other(unlock_error(&error).trim_start_matches("error ")),
    })
}

fn failed(error: Error) -> io::Error {
    io::Error::other(match error {
        Error::InvalidInput => "invalid address, host, port, user or password",
        Error::Io(_) => "account not changed, an old copy of the profile could not be deleted",
        _ => "account not changed, storage failed",
    })
}

fn found(found: bool) -> io::Result<()> {
    match found {
        true => Ok(()),
        false => Err(io::Error::other("no account with this address")),
    }
}

/// The servers named after `add ADDRESS`, and whether the secret is an access token.
fn servers(address: &str, args: &[&str]) -> io::Result<(Servers, bool)> {
    let server = |host: &str, port: &str, security: &str, user: Option<&&str>| {
        Ok::<_, io::Error>(Server {
            host: host.into(),
            port: port.parse().map_err(|_| failed(Error::InvalidInput))?,
            starttls: security == "starttls",
            user: (*user.unwrap_or(&address)).into(),
        })
    };
    let servers = match *args {
        [host, port, security @ ("tls" | "starttls"), ref user @ ..] if user.len() <= 1 => {
            Servers::Smtp(server(host, port, security, user.first())?)
        }
        [
            "imap",
            host,
            port,
            "smtp",
            smtp,
            smtp_port,
            security @ ("tls" | "starttls"),
            ref users @ ..,
        ] if users.len() <= 2 => Servers::Imap {
            imap: server(host, port, "tls", users.first())?,
            smtp: server(smtp, smtp_port, security, users.get(1))?,
        },
        ["jmap", host, port, "password", ref user @ ..] if user.len() <= 1 => {
            Servers::Jmap(server(host, port, "tls", user.first())?)
        }
        ["jmap", host, port, "token"] => {
            return Ok((Servers::Jmap(server(host, port, "tls", None)?), true));
        }
        _ => return Err(io::Error::other(USAGE)),
    };
    Ok((servers, false))
}

pub enum Change {
    Add(Account),
    Remove(String),
    AddCalendar(Calendar),
    RemoveCalendar(String),
}

impl Change {
    /// `args` are those after `aetherd account add ADDRESS`.
    fn add(address: &str, args: &[&str], secret: Zeroizing<String>) -> io::Result<Self> {
        let (servers, token) = servers(address, args)?;
        let account = Account {
            address: address.into(),
            secret,
            token,
            servers,
        };
        // The transport needs an address that lettre accepts as a sender.
        match account.is_valid() && address.parse::<lettre::Address>().is_ok() {
            true => Ok(Self::Add(account)),
            false => Err(failed(Error::InvalidInput)),
        }
    }

    /// Reads the body of a request, which begins with the passphrase.
    pub fn read(command: u8, body: &str) -> io::Result<(Zeroizing<String>, Self)> {
        let lines: Vec<_> = body.split('\n').collect();
        let (pass, change) = match lines[..] {
            [pass, secret, address, ref args @ ..] if command == ADD => {
                let secret = Zeroizing::new(secret.to_owned());
                let change = Self::add(address, args, secret);
                // The usage of the terminal means nothing to the window.
                (
                    pass,
                    change.map_err(|error| match error.to_string() == USAGE {
                        true => invalid(),
                        false => error,
                    })?,
                )
            }
            [pass, address] if command == REMOVE => (pass, Self::Remove(address.into())),
            [pass, link, name] if command == ADD_CALENDAR => {
                (pass, Self::AddCalendar(calendar::new(name, link)?))
            }
            [pass, name] if command == REMOVE_CALENDAR => (pass, Self::RemoveCalendar(name.into())),
            _ => return Err(invalid()),
        };
        Ok((Zeroizing::new(pass.to_owned()), change))
    }

    /// Returns the ID of what is new. After an error nothing is changed.
    pub fn make(&self, store: &mut Store) -> io::Result<Option<u64>> {
        match self {
            Self::Add(account) => {
                store
                    .add_account(account)
                    .map(Some)
                    .map_err(|error| match error {
                        Error::Conflict => io::Error::other("this address already has an account"),
                        error => failed(error),
                    })
            }
            Self::Remove(address) => {
                let removed = store.remove_account(address).map_err(|error| match error {
                    Error::Conflict => io::Error::other("this account still has unfinished mail"),
                    error => failed(error),
                })?;
                found(removed).map(|()| None)
            }
            Self::AddCalendar(new) => calendar::add(store, new).map(Some),
            Self::RemoveCalendar(name) => calendar::remove(store, name).map(|()| None),
        }
    }
}

pub fn run(profile: &Path, args: &[&str]) -> io::Result<()> {
    match *args {
        ["list"] => {
            let [pass] = secrets()?;
            for (id, account) in open(profile, &pass)?.accounts().map_err(failed)? {
                let address = account.address;
                let at = |server: &Server| format!("{}:{}", server.host, server.port);
                let sending = |smtp: &Server| {
                    let security = if smtp.starttls { "starttls" } else { "tls" };
                    format!("{} {security} {}", at(smtp), smtp.user)
                };
                let servers = match &account.servers {
                    Servers::Smtp(smtp) => sending(smtp),
                    Servers::Imap { imap, smtp } => {
                        format!("imap {} {} smtp {}", at(imap), imap.user, sending(smtp))
                    }
                    Servers::Jmap(jmap) if account.token => format!("jmap {} token", at(jmap)),
                    Servers::Jmap(jmap) => format!("jmap {} password {}", at(jmap), jmap.user),
                };
                println!("{id} {address} {servers}");
            }
            Ok(())
        }
        ["add", address, ref args @ ..] => {
            // Wrong arguments are named before anything is read.
            let syncs = !matches!(servers(address, args)?.0, Servers::Smtp(_));
            let [pass, secret] = secrets()?;
            let change = Change::add(address, args, secret)?;
            let id = change.make(&mut open(profile, &pass)?)?;
            let id = id.unwrap_or_default();
            println!("added account {id}, used from the next unlock");
            if syncs {
                println!("its mail syncs only while the daemon runs as aetherd serve --sync");
            }
            Ok(())
        }
        ["password", address] => {
            let [pass, password] = secrets()?;
            let changed = open(profile, &pass)?.set_secret(address, &password);
            found(changed.map_err(failed)?)
        }
        ["remove", address] => {
            let [pass] = secrets()?;
            let change = Change::Remove(address.into());
            change.make(&mut open(profile, &pass)?).map(drop)
        }
        _ => Err(io::Error::other(USAGE)),
    }
}
