use crate::{Error, Reader, Result, Store};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::ops::RangeInclusive;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::Duration;
use zeroize::Zeroizing;

/// Versions that can be upgraded. The copy that is kept of one holds old passwords and mail.
const OLD: RangeInclusive<i64> = 6..=10;
const KEEP_COPY: Duration = Duration::from_secs(7 * 24 * 60 * 60);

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

    /// The code as it is shown, in groups of four.
    pub fn grouped(&self) -> Zeroizing<String> {
        // Room for all of it, because growing would leave copies behind.
        let mut text = Zeroizing::new(String::with_capacity(2 * self.0.len()));
        for (n, digit) in self.0.chars().enumerate() {
            if n > 0 && n % 4 == 0 {
                text.push('-');
            }
            text.push(digit);
        }
        text
    }
}

/// A code as someone typed it.
fn typed(code: &str) -> Zeroizing<String> {
    let mut key = Zeroizing::new(String::with_capacity(code.len()));
    let digits = code.chars().filter(|c| !c.is_whitespace() && *c != '-');
    key.extend(digits.map(|c| c.to_ascii_lowercase()));
    key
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

/// Makes a new or renamed folder durable.
fn sync_parent(dir: &Path) -> Result<()> {
    let parent = dir.parent().filter(|p| !p.as_os_str().is_empty());
    Ok(File::open(parent.unwrap_or(Path::new(".")))?.sync_all()?)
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

const NEW: &str = concat!(
    "BEGIN IMMEDIATE;",
    include_str!("schema.sql"),
    include_str!("mail.sql"),
    include_str!("writing.sql"),
    include_str!("calendar.sql"),
    "COMMIT;"
);
const V9: &str = concat!(
    "BEGIN IMMEDIATE;",
    include_str!("migrate-v9.sql"),
    include_str!("mail.sql"),
    "COMMIT;"
);
const V10: &str = concat!("BEGIN IMMEDIATE;", include_str!("writing.sql"), "COMMIT;");
const V11: &str = concat!("BEGIN IMMEDIATE;", include_str!("calendar.sql"), "COMMIT;");

/// 0 if this is not a profile.
fn version(db: &Connection) -> Result<i64> {
    let id: i64 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    let version = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    Ok(if id == 0x41455448 { version } else { 0 })
}

fn copy_of(dir: &Path, version: i64) -> PathBuf {
    dir.join(format!("profile.v{version}.db"))
}

fn delete_copy(dir: &Path, version: i64) -> Result<()> {
    match fs::remove_file(copy_of(dir, version)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        deleted => deleted?,
    }
    Ok(File::open(dir)?.sync_all()?)
}

/// Deletes the copies that migrations kept. Fine if there are none.
pub(crate) fn delete_copies(dir: &Path) -> Result<()> {
    OLD.into_iter()
        .try_for_each(|version| delete_copy(dir, version))
}

/// Turns an older profile into the current version. First keeps a checked copy, which opens with
/// the same passphrase and recovery code. After any failure the profile can still be upgraded.
fn migrate(dir: &Path, key: &str, db: Connection, from: i64) -> Result<Connection> {
    // Leaves no write-ahead log, so that the file alone is the whole profile.
    let mode: String = db.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))?;
    if mode != "delete" {
        return Err(Error::Busy);
    }
    drop(db);
    let file = dir.join("profile.db");
    // A crash can leave this one behind. The next try overwrites it.
    let staging = dir.join(format!("profile.v{from}.new"));
    fs::copy(&file, &staging)?;
    let copy = connect(&staging, key, false)?;
    // After a crash, a journal file would be applied to the next copy.
    copy.pragma_update(None, "journal_mode", "MEMORY")?;
    // It may be sent before someone goes back to the copy, and must not be sent twice.
    copy.execute(
        "UPDATE submission_recipient SET state='unknown' WHERE state IN ('queued','deferred')",
        [],
    )?;
    // The user may take a move back before someone goes back to the copy. It could be a deletion.
    copy.execute(
        "UPDATE intent SET refusal=iif(state='uncertain','unconfirmed','conflict'),state='refused'
        WHERE state IN ('pending','uncertain','blocked') AND substr(payload,1,1)=X'3E'",
        [],
    )?;
    if from >= 10 {
        // The copy of a sent mail may be in its folder before someone goes back, and then a second
        // one would be too many.
        copy.execute(
            "UPDATE submission SET copy='failed' WHERE copy='wanted'",
            [],
        )?;
    }
    let check: String = copy.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" || version(&copy)? != from {
        return Err(Error::Unreadable);
    }
    drop(copy);
    File::open(&staging)?.sync_all()?;
    fs::rename(staging, copy_of(dir, from))?;
    File::open(dir)?.sync_all()?;
    let db = connect(&file, key, false)?;
    if from == 6 {
        db.execute_batch(include_str!("migrate-v7.sql"))?;
    }
    if from < 9 {
        db.execute_batch(V9)?;
    }
    if from < 10 {
        db.execute_batch(V10)?;
    }
    db.execute_batch(V11)?;
    Ok(db)
}

fn profile(dir: &Path, key: &str, create: bool) -> Result<Connection> {
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::InvalidInput);
    }
    let db = connect(&dir.join("profile.db"), key, create)?;
    if create {
        db.execute_batch(NEW)?;
    }
    let db = match version(&db)? {
        11 => db,
        old if OLD.contains(&old) => migrate(dir, key, db, old)?,
        _ => return Err(Error::UnsupportedSchema),
    };
    let mode: String = db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    if mode != "wal" {
        return Err(Error::UnsafeProfile);
    }
    // A crash or lock can leave an outgoing attempt half done. Settle it before anyone reads.
    crate::outbox::recover(&db)?;
    // A time in the future must not keep it forever.
    let expired = |version| {
        let copy = copy_of(dir, version).symlink_metadata();
        let made = copy.and_then(|meta| meta.modified());
        made.is_ok_and(|made| !made.elapsed().is_ok_and(|age| age < KEEP_COPY))
    };
    for old in OLD.filter(|version| expired(*version)) {
        // No reason to refuse the profile. The next unlock tries again.
        let _ = delete_copy(dir, old);
    }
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

fn key_of(dir: &Path, pass: &str) -> Result<RecoveryKey> {
    read_key(&dir.join("key.db"), pass).map_err(|error| match error {
        Error::Io(std::io::ErrorKind::NotFound) => Error::NoKey,
        error => error,
    })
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
        sync_parent(dir)?;
        Ok(key)
    }

    /// Deletes a profile that was created but never confirmed. Fine if there is none.
    pub fn discard(new: &Path) -> Result<()> {
        // Keeps it from being confirmed meanwhile.
        let _lock = match lock(new) {
            Err(Error::Io(std::io::ErrorKind::NotFound)) => return Ok(()),
            guard => guard?,
        };
        Ok(fs::remove_dir_all(new)?)
    }

    /// Opens the profile at `new` with its recovery code, which shows that the user has it, and
    /// then moves the profile to `dir`. Never replaces another one.
    pub fn confirm(new: &Path, dir: &Path, code: &str) -> Result<()> {
        preflight()?;
        let _lock = lock(new)?;
        drop(profile(new, &typed(code), false)?);
        fs::rename(new, dir)?;
        sync_parent(dir)
    }

    pub fn unlock(dir: &Path, passphrase: &str) -> Result<Self> {
        Ok(Self::open(dir, passphrase)?.0)
    }

    pub fn unlock_for_reading(dir: &Path, passphrase: &str) -> Result<(Self, Reader)> {
        let (store, key) = Self::open(dir, passphrase)?;
        let reader = Reader::open(dir, key.expose())?;
        Ok((store, reader))
    }

    /// Fails unless this is the passphrase. The profile may be in use.
    pub fn check(dir: &Path, passphrase: &str) -> Result<()> {
        let pass = passkey(passphrase)?;
        preflight()?;
        key_of(dir, &pass).map(drop)
    }

    fn open(dir: &Path, passphrase: &str) -> Result<(Self, RecoveryKey)> {
        let pass = passkey(passphrase)?;
        preflight()?;
        let guard = lock(dir)?;
        let key = key_of(dir, &pass)?;
        let db = profile(dir, key.expose(), false)?;
        let store = Self {
            db,
            dir: dir.into(),
            _lock: guard,
        };
        Ok((store, key))
    }

    /// Validate an offline code before replacing the passphrase wrapper.
    /// This does not revoke the recovery code or previous copies of the wrapper.
    pub fn recover(dir: &Path, code: &str, new_passphrase: &str) -> Result<Self> {
        let pass = passkey(new_passphrase)?;
        preflight()?;
        let guard = lock(dir)?;
        let code = typed(code);
        let db = profile(dir, &code, false)?;
        wrap(dir, &pass, &code)?;
        Ok(Self {
            db,
            dir: dir.into(),
            _lock: guard,
        })
    }
}
