//! `aetherd account`: edits mail accounts directly in the locked profile (ADR-0008), so no
//! password crosses the control socket. The daemon reads accounts at the next unlock.
use crate::{secrets, unlock_error};
use aether_storage::{Account, Error, Server, Servers, Store};
use std::{io, path::Path};

const USAGE: &str = "usage: aetherd account list
       aetherd account add ADDRESS HOST PORT tls|starttls [USER]
       aetherd account password ADDRESS
       aetherd account remove ADDRESS
Pipe the passphrase through stdin. add and password read the account's password from a second line.";

fn open(profile: &Path, pass: &str) -> io::Result<Store> {
    Store::unlock(profile, pass).map_err(|error| match error {
        Error::Busy => io::Error::other("profile in use, run aetherd lock first"),
        error => io::Error::other(unlock_error(&error).trim_start_matches("error ")),
    })
}

fn failed(error: Error) -> io::Error {
    io::Error::other(match error {
        Error::InvalidInput => "invalid address, host, port, user or password",
        _ => "account not changed, storage failed",
    })
}

fn found(found: bool) -> io::Result<()> {
    match found {
        true => Ok(()),
        false => Err(io::Error::other("no account with this address")),
    }
}

pub fn run(profile: &Path, args: &[&str]) -> io::Result<()> {
    match *args {
        ["list"] => {
            let [pass] = secrets()?;
            for (id, account) in open(profile, &pass)?.accounts().map_err(failed)? {
                let address = account.address;
                // `add` only knows SMTP servers yet.
                let (Servers::Smtp(server)
                | Servers::Imap { smtp: server, .. }
                | Servers::Jmap(server)) = account.servers;
                let Server {
                    host,
                    port,
                    starttls,
                    user,
                } = server;
                let security = if starttls { "starttls" } else { "tls" };
                println!("{id} {address} {host}:{port} {security} {user}");
            }
            Ok(())
        }
        [
            "add",
            address,
            host,
            port,
            security @ ("tls" | "starttls"),
            ref user @ ..,
        ] if user.len() <= 1 => {
            // The transport needs an address that lettre accepts as a sender.
            if address.parse::<lettre::Address>().is_err() {
                return Err(failed(Error::InvalidInput));
            }
            let port = port.parse().map_err(|_| failed(Error::InvalidInput))?;
            let [pass, password] = secrets()?;
            let account = Account {
                address: address.into(),
                secret: password,
                token: false,
                servers: Servers::Smtp(Server {
                    host: host.into(),
                    port,
                    starttls: security == "starttls",
                    user: (*user.first().unwrap_or(&address)).into(),
                }),
            };
            let added = open(profile, &pass)?.add_account(&account);
            let id = added.map_err(|error| match error {
                Error::Conflict => io::Error::other("this address already has an account"),
                error => failed(error),
            })?;
            println!("added account {id}, used from the next unlock");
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
