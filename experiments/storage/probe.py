"""Disposable SQLCipher CLI trial. Only synthetic data and throwaway keys."""
import secrets
import select
import subprocess
import tempfile
from pathlib import Path

KEY, BACKUP = (secrets.token_hex(32) for _ in range(2))
TEXT = "aether" + secrets.token_hex(16)
BLOB = secrets.token_bytes(128) * 256


def run(file, sql, key=KEY, *, reject=False):
    prefix = f"PRAGMA key='{key}';\n" if key else ""
    result = subprocess.run(
        ["sqlcipher", "-batch", "-bail", file],
        input=prefix + sql,
        text=True,
        capture_output=True,
        timeout=20,
    )
    if reject:
        assert result.returncode and "not a database" in result.stderr, result.stderr
    else:
        assert result.returncode == 0, result.stderr
    return result.stdout.strip().splitlines()


def inspect_files(folder):
    for file in folder.iterdir():
        data = file.read_bytes()
        assert TEXT.encode() not in data and BLOB not in data, file.name
        assert not data.startswith(b"SQLite format 3"), file.name


def trial(folder):
    version = run(":memory:", """
PRAGMA cipher_version;
SELECT sqlite_version(), sqlite_compileoption_used('ENABLE_FTS5'),
       sqlite_compileoption_used('TEMP_STORE=3');
""", None)
    assert len(version) == 2 and version[1].endswith("|1|1"), version
    print(*version)
    db = folder / "main.db"
    backup = folder / "backup.db"
    with subprocess.Popen(
        ["sqlcipher", "-batch", "-bail", db],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
    ) as writer:
        try:
            writer.stdin.write(f"""
.output /dev/null
PRAGMA key='{KEY}';
PRAGMA journal_mode=WAL;
PRAGMA synchronous=FULL;
PRAGMA wal_autocheckpoint=0;
CREATE TABLE state(cursor TEXT, pending TEXT, attachment BLOB);
CREATE VIRTUAL TABLE search USING fts5(body);
PRAGMA wal_checkpoint(TRUNCATE);
BEGIN;
INSERT INTO state VALUES('s1','delete',X'{BLOB.hex()}');
INSERT INTO search VALUES('{TEXT}');
COMMIT;
BEGIN;
UPDATE state SET cursor='s2', pending=NULL;
DELETE FROM search;
.output stdout
.print ready
""")
            writer.stdin.flush()
            assert select.select([writer.stdout], [], [], 10)[0], "writer timeout"
            assert writer.stdout.readline().strip() == "ready"
            assert (folder / "main.db-wal").stat().st_size > 32
            assert (folder / "main.db-shm").exists()
            inspect_files(folder)
        finally:
            if writer.poll() is None:
                writer.kill()
            writer.wait()

    verify = f"""
SELECT cursor, pending, attachment=X'{BLOB.hex()}' FROM state;
SELECT count(*) FROM search WHERE search MATCH '{TEXT}';
PRAGMA integrity_check;
PRAGMA cipher_integrity_check;
"""
    expected = ["s1|delete|1", "1", "ok"]
    assert run(db, verify)[-3:] == expected
    # Interrupt the replacement copy before publishing it, leaving the source intact.
    partial = folder / "partial.db"
    run(db, f"""
ATTACH DATABASE '{partial}' AS snapshot KEY '{BACKUP}';
BEGIN;
SELECT sqlcipher_export('snapshot');
ROLLBACK;
DETACH DATABASE snapshot;
""")
    assert run(partial, "SELECT count(*) FROM sqlite_master;", BACKUP)[-1] == "0"
    assert run(db, verify)[-3:] == expected
    for key in (None, BACKUP):
        run(db, "SELECT count(*) FROM sqlite_master;", key, reject=True)
    run(db, f"""
ATTACH DATABASE '{backup}' AS snapshot KEY '{BACKUP}';
SELECT sqlcipher_export('snapshot');
DETACH DATABASE snapshot;
""")
    assert run(backup, verify, BACKUP)[-3:] == expected
    run(backup, "SELECT count(*) FROM sqlite_master;", KEY, reject=True)
    run(backup, f"PRAGMA rekey='{KEY}';", BACKUP)
    assert run(backup, verify, KEY)[-3:] == expected
    run(backup, "SELECT count(*) FROM sqlite_master;", BACKUP, reject=True)
    inspect_files(folder)
    print("PASS: WAL crash, pending intent, FTS5, BLOB, key rejection, export rollback, rekey and canaries")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    with tempfile.TemporaryDirectory() as tmp:
        trial(Path(tmp))
