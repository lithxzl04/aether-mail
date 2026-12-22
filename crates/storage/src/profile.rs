use crate::{Error, Result, Store};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Once;
use zeroize::Zeroizing;

/// Possession grants full access. Never print, log or store beside the profile.
pub struct RecoveryKey(Zeroizing<String>);

impl RecoveryKey {
    fn generate() -> Result<Self> {
        use std::fmt::Write;
        let mut bytes = Zeroizing::new([0u8; 32]);
        getrandom::fill(&mut *bytes).map_err(|_| Error::Io(std::io::ErrorKind::Other))?;
        let mut key = Zeroizing::new(String::with_capacity(64));
        for byte in bytes.iter() {
            write!(key, "{byte:02x}").expect("writing into a String");
        }
        Ok(Self(key))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

fn preflight() -> Result<()> {
    // SQLite counts as initialized before SQLCipher's own setup has finished, so a second
    // thread could open its first database without a cipher and fail. One open must finish.
    static FIRST: Once = Once::new();
    FIRST.call_once(|| drop(Connection::open_in_memory()));
    let version: Option<String> = Connection::open_in_memory()?
        .query_row("PRAGMA cipher_version", [], |row| row.get(0))
        .optional()?;
    if version.is_none_or(|v| !v.starts_with("4.")) {
        return Err(Error::NoCipher);
    }
    Ok(())
}

fn lock(dir: &Path) -> Result<File> {
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
        return Err(Error::UnsafeProfile);
    }
    let handle = File::open(dir)?;
    handle.try_lock().map_err(|e| match e {
        std::fs::TryLockError::WouldBlock => Error::Busy,
        std::fs::TryLockError::Error(err) => err.into(),
    })?;
    Ok(handle)
}

fn passkey(passphrase: &str) -> Result<Zeroizing<String>> {
    if passphrase.trim().is_empty() || passphrase.len() > 4096 {
        return Err(Error::InvalidInput);
    }
    // Keep user input out of SQLCipher's special raw key syntax.
    Ok(Zeroizing::new(format!("aether-v1:{passphrase}")))
}

fn connect(path: &Path, key: &str, create: bool) -> Result<Connection> {
    if create {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
    }
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || meta.permissions().mode() & 0o077 != 0 {
        return Err(Error::UnsafeProfile);
    }
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.key(Some("main"), key, false)?;
    db.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))?;
    db.execute_batch("PRAGMA temp_store=MEMORY; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;")?;
    Ok(db)
}

/// 0 if this is not a profile.
fn version(db: &Connection) -> Result<i64> {
    let id: i64 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    let version = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    Ok(if id == 0x41455448 { version } else { 0 })
}

/// Turns a v6 profile into v7. First keeps a checked copy as `profile.v6.db`, which opens with the
/// same passphrase and recovery code. After any failure the profile is still v6.
// shortcut: nothing deletes that copy, and it holds old passwords and mail. Decide when it may
// go before real accounts (backlog I).
fn migrate(dir: &Path, key: &str, db: Connection) -> Result<Connection> {
    // Leaves no write-ahead log, so that the file alone is the whole profile.
    let mode: String = db.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))?;
    if mode != "delete" {
        return Err(Error::Busy);
    }
    drop(db);
    let file = dir.join("profile.db");
    // A crash can leave this one behind. The next try overwrites it.
    let staging = dir.join("profile.v6.new");
    fs::copy(&file, &staging)?;
    let copy = connect(&staging, key, false)?;
    let check: String = copy.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" || version(&copy)? != 6 {
        return Err(Error::Unreadable);
    }
    drop(copy);
    File::open(&staging)?.sync_all()?;
    fs::rename(staging, dir.join("profile.v6.db"))?;
    File::open(dir)?.sync_all()?;
    let db = connect(&file, key, false)?;
    db.execute_batch(include_str!("migrate-v7.sql"))?;
    Ok(db)
}

fn profile(dir: &Path, key: &str, create: bool) -> Result<Connection> {
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::InvalidInput);
    }
    let db = connect(&dir.join("profile.db"), key, create)?;
    if create {
        db.execute_batch(include_str!("schema.sql"))?;
    }
    let db = match version(&db)? {
        7 => db,
        6 => migrate(dir, key, db)?,
        _ => return Err(Error::UnsupportedSchema),
    };
    let mode: String = db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    if mode != "wal" {
        return Err(Error::UnsafeProfile);
    }
    // A crash or lock can leave an outgoing attempt half done. Settle it before anyone reads.
    crate::outbox::recover(&db)?;
    Ok(db)
}

fn read_key(path: &Path, pass: &str) -> Result<RecoveryKey> {
    let db = connect(path, pass, false)?;
    Ok(RecoveryKey(db.query_row(
        "SELECT secret FROM key_v1 WHERE id=1",
        [],
        |r| r.get::<_, String>(0).map(Zeroizing::new),
    )?))
}

fn wrap(dir: &Path, pass: &str, secret: &str) -> Result<()> {
    // A crash before rename must not prevent a later recovery attempt.
    let nonce = getrandom::u64().map_err(|_| Error::Io(std::io::ErrorKind::Other))?;
    let staging = dir.join(format!("key-{nonce:016x}.new"));
    let db = connect(&staging, pass, true)?;
    db.execute_batch(
        "CREATE TABLE key_v1(id INTEGER PRIMARY KEY CHECK(id=1), secret TEXT NOT NULL) STRICT;",
    )?;
    db.execute("INSERT INTO key_v1 VALUES(1, ?1)", [secret])?;
    drop(db);
    if read_key(&staging, pass)?.expose() != secret {
        return Err(Error::Unreadable);
    }
    fs::rename(staging, dir.join("key.db"))?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

impl Store {
    /// Create a new directory under a trusted parent. Save the returned code offline
    /// and verify it before accepting user data. Existing profiles are never reused.
    pub fn create(dir: &Path, passphrase: &str) -> Result<RecoveryKey> {
        let pass = passkey(passphrase)?;
        preflight()?;
        let key = RecoveryKey::generate()?;
        DirBuilder::new().mode(0o700).create(dir)?;
        let _lock = lock(dir)?;
        drop(profile(dir, key.expose(), true)?);
        wrap(dir, &pass, key.expose())?;
        File::open(
            dir.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )?
        .sync_all()?;
        Ok(key)
    }

    pub fn unlock(dir: &Path, passphrase: &str) -> Result<Self> {
        let pass = passkey(passphrase)?;
        preflight()?;
        let guard = lock(dir)?;
        let key = read_key(&dir.join("key.db"), &pass)?;
        let db = profile(dir, key.expose(), false)?;
        Ok(Self { db, _lock: guard })
    }

    /// Validate an offline code before replacing the passphrase wrapper.
    /// This does not revoke the recovery code or previous copies of the wrapper.
    pub fn recover(dir: &Path, code: &str, new_passphrase: &str) -> Result<Self> {
        let pass = passkey(new_passphrase)?;
        preflight()?;
        let guard = lock(dir)?;
        let db = profile(dir, code, false)?;
        wrap(dir, &pass, code)?;
        Ok(Self { db, _lock: guard })
    }
}
