//! Blocking, single-owner profile store. Run on the service's storage thread.
//! Dropping the store closes the database and releases the profile lock.
#![forbid(unsafe_code)]

mod account;
mod calendar;
mod content;
mod draft;
mod flag;
mod moving;
mod outbox;
mod profile;
mod read;
mod sync;

use rusqlite::Connection;
use std::fs::File;
use std::path::PathBuf;

pub use account::{Account, Sender, Server, Servers};
pub use calendar::{Calendar, Event, ListedCalendar, StoredEvent};
pub use content::{Attachment, Origin, Text};
pub use draft::{Departing, Draft, DraftFile, Heading, MAX_BODY, MAX_FILES, Saved};
pub use flag::Mutation;
pub use moving::{Asked, Goal, Move, Wish};
pub use outbox::{
    Attempt, Ended, Filed, Filing, MAX_ATTEMPTS, MAX_MESSAGE, Outgoing, RecipientState,
    RecipientStatus, Reply, Resolution, Submission,
};
pub use profile::RecoveryKey;
pub use read::{Listed, Reader, Row, Shown, Spot, State};
pub use sync::{Change, Envelope, Marks, Operation, OperationState, Page, Place, Refusal};

pub struct Store {
    db: Connection,
    dir: PathBuf,
    _lock: File,
}

/// Stops the statement running on the owner thread from another thread.
/// The surrounding transaction fails and rolls back. Has no effect between
/// statements, so repeat it until the owner stops. Harmless after close.
pub struct Interrupter(rusqlite::InterruptHandle);

impl Interrupter {
    pub fn interrupt(&self) {
        self.0.interrupt();
    }
}

impl Store {
    pub fn interrupter(&self) -> Interrupter {
        Interrupter(self.db.get_interrupt_handle())
    }

    /// Grows with every row that this store writes, and never otherwise.
    pub fn writes(&self) -> u64 {
        self.db.total_changes()
    }
}

/// Deliberately omit SQL text, file paths, cursor values and payloads.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidInput,
    UnsafeProfile,
    Busy,
    NoCipher,
    Unreadable,
    /// The file with the wrapped key is missing. The recovery code makes a new one.
    NoKey,
    UnsupportedSchema,
    Io(std::io::ErrorKind),
    Database(Option<rusqlite::ErrorCode>),
    Checkpoint(aether_core::CheckpointError),
    Conflict,
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(rusqlite::ErrorCode::NotADatabase) => Self::Unreadable,
            code => Self::Database(code),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.kind())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;
    use aether_core::Scope;
    use std::{env, path::Path, process};

    #[test]
    fn abrupt_exit_preserves_committed_work_only() {
        let scope = Scope { account: 1, id: 1 };
        let pass = "temporary test profile";
        if env::var_os("AETHER_TEST_EXIT_WRITER").is_some() {
            let dir = Path::new("fixture");
            let _code = Store::create(dir, pass).unwrap();
            let mut db = Store::unlock(dir, pass).unwrap();
            let initial = db.checkpoint(scope).unwrap();
            let saved = db
                .apply(
                    &initial,
                    Page::Complete("s1".into()),
                    &[Change::Put {
                        id: "7",
                        body: "durable",
                        envelope: &Envelope::default(),
                        marks: &Marks::default(),
                    }],
                )
                .unwrap();
            db.enqueue(
                &saved,
                &Operation {
                    id: [1; 16],
                    payload: vec![1],
                },
            )
            .unwrap();
            db.db
                .execute_batch(
                    "BEGIN IMMEDIATE;
                DELETE FROM message;
                UPDATE scope SET cursor='s2';
                DELETE FROM intent;",
                )
                .unwrap();
            // Skip Rust destructors and SQLite close/rollback.
            process::exit(77);
        }

        let tmp = tempfile::tempdir().unwrap();
        let status = process::Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "tests::abrupt_exit_preserves_committed_work_only",
            ])
            .current_dir(tmp.path())
            .env("AETHER_TEST_EXIT_WRITER", "1")
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(77));
        let mut db = Store::unlock(&tmp.path().join("fixture"), pass).unwrap();
        assert_eq!(db.checkpoint(scope).unwrap().cursor(), Some("s1"));
        assert_eq!(db.search(scope, "durable").unwrap(), ["7"]);
        assert_eq!(db.claim(scope).unwrap().unwrap().payload, [1]);
    }
}
