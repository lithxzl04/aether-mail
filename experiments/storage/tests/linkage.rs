//! Synthetic keys only. This exercises linkage, not production key handling.
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::path::Path;

const FIXTURE: &str = "synthetic probe passphrase";

#[derive(Debug)]
enum Refusal {
    NoCodec,
    EmptyKey,
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for Refusal {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}

fn open(path: &Path, key: &str, create: bool) -> Result<Connection, Refusal> {
    if key.is_empty() {
        return Err(Refusal::EmptyKey);
    }
    let version: Option<String> = Connection::open_in_memory()?
        .query_row("PRAGMA cipher_version", [], |row| row.get(0))
        .optional()?;
    if version.is_none_or(|v| v.trim().is_empty()) {
        return Err(Refusal::NoCodec);
    }

    // All files belong to a private temporary directory owned by this test.
    if create {
        std::fs::File::create_new(path).unwrap();
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.pragma_update(None, "key", key)?;
    db.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))?;
    if !create {
        db.query_row("SELECT cursor FROM state", [], |_| Ok(()))?;
    }
    Ok(db)
}

#[test]
fn missing_key_never_creates_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile");
    assert!(matches!(open(&path, "", true), Err(Refusal::EmptyKey)));
    assert!(!path.exists());
}

#[test]
fn linkage_control() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile");
    if !cfg!(feature = "cipher") {
        // SQLite accepts an unknown PRAGMA without enforcing encryption.
        let control = dir.path().join("unguarded-control");
        let db = Connection::open(&control).unwrap();
        db.pragma_update(None, "key", FIXTURE).unwrap();
        db.execute_batch("CREATE TABLE example(id INTEGER);")
            .unwrap();
        drop(db);
        assert!(
            std::fs::read(control)
                .unwrap()
                .starts_with(b"SQLite format 3")
        );
        assert!(matches!(open(&path, FIXTURE, true), Err(Refusal::NoCodec)));
        assert!(!path.exists());
        return;
    }

    assert!(matches!(
        open(&path, FIXTURE, false),
        Err(Refusal::Database(_))
    ));
    assert!(!path.exists());
    let db = open(&path, FIXTURE, true).unwrap();
    let version: String = db
        .query_row("PRAGMA cipher_version", [], |r| r.get(0))
        .unwrap();
    println!("SQLCipher {version}, SQLite {}", rusqlite::version());
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
        CREATE TABLE state(cursor TEXT NOT NULL);
        CREATE VIRTUAL TABLE search USING fts5(body);
        BEGIN;
        INSERT INTO state VALUES ('s1');
        INSERT INTO search VALUES ('syntheticcanary');
        COMMIT;",
    )
    .unwrap();
    drop(db);
    let bytes = std::fs::read(&path).unwrap();
    assert!(!bytes.starts_with(b"SQLite format 3"));
    assert!(
        !bytes
            .windows(b"syntheticcanary".len())
            .any(|b| b == b"syntheticcanary")
    );
    assert_rejected(&path, "incorrect fixture");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let db = open(&path, FIXTURE, false).unwrap();
    let state: String = db
        .query_row("SELECT cursor FROM state", [], |r| r.get(0))
        .unwrap();
    assert_eq!(state, "s1");
    let hits: i64 = db
        .query_row(
            "SELECT count(*) FROM search WHERE search MATCH 'syntheticcanary'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(hits, 1);
}

fn assert_rejected(path: &Path, key: &str) {
    let Err(Refusal::Database(err)) = open(path, key, false) else {
        panic!("expected schema read to reject the file");
    };
    assert_eq!(
        err.sqlite_error_code(),
        Some(rusqlite::ErrorCode::NotADatabase)
    );
}

#[cfg(feature = "cipher")]
#[test]
fn existing_plaintext_is_never_adopted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plaintext");
    Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE state(cursor TEXT); INSERT INTO state VALUES ('s1');")
        .unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(before.starts_with(b"SQLite format 3"));
    assert_rejected(&path, FIXTURE);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}
