# Encrypted storage evidence • 2026-12-22

[Requirement](../decisions/ADR-0002-encryption.md) · [recommended design](../design/encrypted-storage.md) · [reproduction](../../experiments/storage/README.md)

## E2 • Engine and binding boundary

High confidence for the local CLI. The root flake.lock Nix input produced SQLCipher Community 4.21.0 with SQLite 3.54.1. Runtime probes returned ENABLE_FTS5 and TEMP_STORE=3. The SQLite version exceeds the [WAL fix](https://sqlite.org/wal.html#the_wal_reset_bug) threshold in Y2. [SQLCipher design](https://www.zetetic.net/sqlcipher/design/) documents encrypted WAL page data. [SQLite temporary files](https://www.sqlite.org/tempfiles.html) distinguishes temporary storage from journals. No blanket confidentiality claim for file sizes, SHM or process memory.

The [rusqlite build notes](https://github.com/rusqlite/rusqlite#notes-on-building-rusqlite-and-libsqlite3-sys) distinguish external and bundled builds. Test external SQLCipher linking first to match this probe. Require runtime cipher detection, an encrypted reopen test, dependency feature inspection and actual linked version checks in Rust. Plain SQLite must fail startup before creating data. [Community licensing](https://www.zetetic.net/sqlcipher/license/) requires attribution. Review native dependencies, security updates, licensing and Nix linkage before adoption. This CLI trial does not clear any Rust or native dependency for shipping.

## E3 • Synthetic interruption and recovery

High confidence for [probe.py](../../experiments/storage/probe.py) only. After a truncate checkpoint, one committed transaction wrote the cursor, pending action, synthetic 32 KiB BLOB and FTS entry. A second transaction changed the cursor, cleared the action and removed search content. The script observed nonempty WAL and present SHM, then killed only the writer before COMMIT. Reopening returned the committed state, exact blob and one search hit. Integrity checks reported no errors. Wrong and missing keys failed schema reads. No exact canary or standard SQLite header was detected in files inspected during the transaction and after export and rekey.

This models abrupt process death, not power loss. Exact byte matching can miss split or transformed plaintext. It cannot establish absence of leakage through swap, logs, crash dumps, editor state or removed files. Add filesystem-level observation, interrupted writes at multiple boundaries and disk-full cases against the actual storage backend.

## E4 • Backup and search

High confidence for the sampled paths. An explicitly rolled-back sqlcipher_export left the destination schema empty and source readable. A completed export opened under its distinct key and rejected the source key. Rekeying this disposable backup succeeded and its prior key stopped working. This did not interrupt rekey or exercise a real restore manager.

The [SQLCipher API](https://www.zetetic.net/sqlcipher/sqlcipher-api/) requires an actual page read to verify a key. Export does not automatically preserve user_version or auto_vacuum. [WAL documentation](https://sqlite.org/wal.html) treats outstanding WAL as database state. Use verified snapshots and preserve schema metadata. [FTS5 secure-delete](https://sqlite.org/fts5.html#the_secure_delete_configuration_option) addresses old index entries visible to SQL readers, a separate issue from disk encryption. Test deletion and index rebuild under the intended retention policy.

## E5 • Attachment trade-off

Medium confidence recommendation. [SQLite incremental BLOB I/O](https://www.sqlite.org/c3ref/blob_open.html) and [rusqlite blob](https://docs.rs/rusqlite/latest/rusqlite/blob/index.html) support partial access. One large fixed allocation is awkward for unknown lengths and long writes. Prefer bounded chunk rows initially to avoid separate key and orphan-file protocols. Measure WAL amplification, cache eviction, backup growth and writer latency before choosing a chunk size or separate encrypted file store. The probe only validates whole-value round trips.

## E6 • Rust linkage and refusal tests • 2026-12-22

High confidence for [these exact builds](../../experiments/storage/Cargo.lock) and [test guard](../../experiments/storage/tests/linkage.rs). [Commands](../../experiments/storage/README.md). rusqlite 0.44.0 with sqlcipher enabled resolved libsqlite3-sys 0.41.0 with the matching feature. Cargo feature trees and ldd confirmed distinct external libraries. The default test loaded Nix libsqlcipher.so 4.21.0 Community with SQLite 3.54.1. Disabling defaults loaded Nix libsqlite3.so 3.54.1. No bundled implementation was selected.

[SQLite PRAGMA rules](https://www.sqlite.org/pragma.html) explain why issuing a key can succeed without encryption. An unguarded SQLite control accepted the key statement and produced a standard plaintext header. Querying [cipher_version](https://www.zetetic.net/sqlcipher/sqlcipher-api/#cipher_version) on an in-memory connection before touching the profile caught this build. The guarded plain build created no profile. Empty keys were refused in both builds.

The encrypted build retained a committed cursor and searchable FTS5 entry across close and reopen. The main file lacked the standard plaintext header and exact canary. Wrong keys and preexisting plaintext both returned NotADatabase on a schema read and left main file bytes unchanged. Treat this as ambiguous unreadable data. Never delete, convert or initialize a replacement automatically. Missing profiles must not be created by an unlock attempt.

Recommend external SQLCipher with a runtime preflight and a keyed schema and profile check for every durable connection. A codec version is a configuration check, not proof of correct key application or protection from a hostile library. Keep actual reopen and negative controls in packaging tests. The trial uses synthetic SQL pragma values, a private temp directory and a minimal table check. Production still needs safe key transport without trace leakage, profile identity, file race protections, backup recovery, packaging and native library review.

## E7 • Workspace integration • 2026-12-22

High confidence for the locked build and [profile code](../../crates/storage/src/profile.rs). rusqlite 0.44.0 enables sqlcipher, modern_sqlite for pregenerated bindings and codec for Connection::key. The latter calls [sqlite3_key_v2](https://www.zetetic.net/sqlcipher/sqlcipher-api/#sqlite3_key), avoiding key interpolation into SQL. SQLCipher applies its passphrase handling. A version prefix keeps the user's passphrase out of raw-key syntax. [SQLCipher 4.21.0 license](https://github.com/sqlcipher/sqlcipher/blob/v4.21.0/LICENSE.md) copied to the storage crate and Nix output. [SQLite synchronous](https://sqlite.org/pragma.html#pragma_synchronous) motivates FULL with WAL.

[getrandom 0.4.4](https://docs.rs/getrandom/0.4.4/getrandom/) supplies 32 random bytes, encoded as 64 lowercase hex characters for offline custody. [zeroize 1.9.2](https://docs.rs/zeroize/1.9.2/zeroize/) clears owned secret buffers on drop. Caller strings, library-internal copies, process dumps and swap remain exposure paths. Both declare Rust 1.85, MIT or Apache-2.0. Test-only tempfile 3.27.0 declares 1.63 and the same license alternatives. Recheck native advisories and packaging before distribution. Cargo audit covers only the locked Rust graph.
