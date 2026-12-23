//! `aetherd account`: edits mail accounts directly in the locked profile (ADR-0008), so no
//! password crosses the control socket. The daemon reads accounts at the next unlock.
use crate::{secrets, unlock_error};
use aether_storage::{Account, Error, Server, Servers, Store};
use std::{io, path::Path};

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

fn open(profile: &Path, pass: &str) -> io::Result<Store> {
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
            let (servers, token) = servers(address, args)?;
            // The transport needs an address that lettre accepts as a sender.
            if address.parse::<lettre::Address>().is_err() {
                return Err(failed(Error::InvalidInput));
            }
            let [pass, secret] = secrets()?;
            let syncs = !matches!(servers, Servers::Smtp(_));
            let account = Account {
                address: address.into(),
                secret,
                token,
                servers,
            };
            let added = open(profile, &pass)?.add_account(&account);
            let id = added.map_err(|error| match error {
                Error::Conflict => io::Error::other("this address already has an account"),
                error => failed(error),
            })?;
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
            let removed = open(profile, &pass)?.remove_account(address);
            found(removed.map_err(|error| match error {
                Error::Conflict => io::Error::other("this account still has unfinished mail"),
                error => failed(error),
            })?)
        }
        _ => Err(io::Error::other(USAGE)),
    }
}
