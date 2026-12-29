# Encrypted storage • implemented subset and future policies

[ADR-0002](../decisions/ADR-0002-encryption.md) settles application-level encryption. [E2–6](../research/encrypted-storage.md) supports trying SQLCipher. [ADR-0003](../decisions/ADR-0003-storage.md) records the implemented subset below. Remaining policies are proposals.

## Storage boundary

Use one service-owned encrypted database per local profile with account-scoped relations. A single unlock enables unified inbox, atomic intent updates and in-database FTS. Compromise of that key exposes every account in the profile. Separate account databases reduce that exposure but complicate unified queries, locks and backup consistency. Field encryption alone leaves ordinary search indexes and operational metadata exposed. Keep durable queues, credentials references, body cache, drafts and calendar alongside encrypted search data. Avoid plaintext side indexes, thumbnail caches and provider URLs in settings.

On open, distinguish new profile creation from opening an existing profile. Never recreate an inaccessible store. Verify the codec, supply the key before schema access, require a successful schema read and validate profile identity and schema version. Apply the same checks to each connection. Use WAL, FULL synchronous writes, foreign keys and bounded reads. Do not log SQL parameters. Key failure, corruption and wrong format may look similar. Preserve files and offer retry or verified restore.

Store attachments as bounded encrypted DB chunks keyed by account, blob ID and ordinal. Stage incomplete chunks with an expected remote version. Commit each batch separately. Publish only after verifying length and integrity, with final metadata and reference in one transaction. Discard or resume stale partials only after checking version. Pin unsent content and draft attachments against eviction. Stream exports only on explicit request and explain the plaintext boundary. Block editor integrations requiring unmanaged plaintext files until recovery and cleanup are designed.

## Key lifecycle and lock state

Prefer a random per-profile database key protected by an established, reviewed key management library. Store only a versioned wrapped key and nonsecret parameters outside the database. Propose a user passphrase for normal unlock and an independently protected offline recovery copy of the same key. Never derive it from provider credentials. Confirm recovery through a test unlock before relying on it. Loss of both methods means loss of local-only drafts and pending actions. Secret Service may provide optional convenience unlock after separate approval. Fail closed if unavailable. No new cryptographic construction.

|State or event|Proposed service behavior|
|---|---|
|Boot or restart|Start locked. No automatic credential retrieval, network sync, plaintext spool or send.|
|Manual unlock|Open and verify storage, then reconcile unfinished work and uncertain submissions before normal scheduling.|
|Last GUI closes|Continue background sync while independently unlocked. Retain an accessible explicit lock command.|
|Manual lock, session lock or suspend|Stop admitting work, cancel fetches, commit or roll back bounded writes, preserve uncertain sends, close readers and writer, clear sensitive UI and notification content, release secrets.|
|Lock signal lost or unreliable|Lock, and refuse to unlock until logind can be heard again ([ADR-0016](../decisions/ADR-0016-session-lock.md)).|

Lock is complete only after all holders release access. Use the pre-send durable uncertainty marker if interruption prevents final acknowledgment. Never equate closing a window with locking the vault. Check display lock signals and suspend ordering on target hardware. Document memory, swap and malicious same-user limitations.

## Backup, rotation and recovery

Prefer a separately encrypted snapshot over copying a live DB file. Quiesce mutations and use an explicit destination key. Include schema version and required settings, verify counts, integrity, FTS, pending operations and draft attachments with a fresh connection. Flush files and directory before publishing. Keep the previous verified generation until the new one is confirmed. Reject partial snapshots. Restore to a separate location. Disable sending on restore until remote effects have been reconciled, since even a previously queued item may have been sent after backup.

Changing a passphrase can rewrap the key. If a key is compromised, rotate the data key via a verified replacement and retire old credentials. Old backups and copied wrappers remain risks. Require free space for two generations and test interruption before and after publication. Never remove the last recoverable generation automatically.

## Remaining policy decisions

Explicit passphrase unlock, the [recovery code](profile-recovery.md) and [locking with the desktop session](session-lock.md) are decided and built. Plaintext exports and unattended access remain undecided.

## Implemented contract • 2026-12-22

[Profile implementation](../../crates/storage/src/profile.rs). Pass a fresh profile path below a trusted private parent on local Linux storage. Store::create requires a nonblank passphrase of at most 4096 bytes and returns the recovery secret. The caller owns passphrase hygiene and secure offline handoff. `aetherd init` shows it, and the profile counts only after `aetherd confirm` opened it with the code ([design](profile-recovery.md)). Never put profiles inside Nix source inputs.

profile.db contains messages, FTS, checkpoints, intents, outgoing mail, and accounts with their passwords ([ADR-0008](../decisions/ADR-0008-account-passwords.md)). SQLCipher runs with `secure_delete` on, so a replaced password is overwritten in the database file. Filesystem snapshots and SSD wear levelling can still keep old encrypted pages. key.db contains the profile secret inside another encrypted database. Creation is exclusive. Unlock requires existing files, owner-private permissions, a directory lock, SQLCipher 4, key verification and supported profile application ID and schema. The service must drop Store to lock. Application lifecycle handling is still required. The guard assumes a trusted parent and does not defend against a malicious same-UID process.

Store::recover opens the existing data with the code before writing a new wrapper. It reopens the encrypted staging database and checks the secret before renaming and syncing the directory. This is not data-key rotation. A crash can leave encrypted staging files or incomplete initial profiles. Never automatically delete them or retry creation over existing files, except in `profile.new`, which holds nothing until it is confirmed. No keychain integration, backup manager, attachment store or session listener exists yet.

## Migration from v7

Opening a v7 profile turns it into v8 in one transaction ([SQL](../../crates/storage/src/migrate-v8.sql), [ADR-0018](../decisions/ADR-0018-reading-mail.md)). It deletes the synced mail, which is then fetched again. Changes that wait to be sent become blocked, as after any new scan. No copy is kept, because accounts and outgoing mail are not touched. An older `aetherd` refuses the profile afterwards.

## Migration

Opening a v6 to v10 profile, with the passphrase or the recovery code, first turns it into v11 ([profile.rs](../../crates/storage/src/profile.rs)). v6, v7 and v8 become v9 ([SQL](../../crates/storage/src/migrate-v9.sql), [ADR-0022](../decisions/ADR-0022-message-text.md)), v9 becomes v10 ([SQL](../../crates/storage/src/writing.sql), [ADR-0026](../decisions/ADR-0026-writing-mail.md)) and v10 becomes v11 ([SQL](../../crates/storage/src/calendar.sql), [ADR-0034](../decisions/ADR-0034-calendar.md)). The last two only add. N is the old version:

1. Move the write-ahead log into `profile.db` and close it.
2. Copy it, open the copy with the key, mark the mail in it that waits to be sent as `unknown`, give up the moves and deletions that wait in it and the copies for the folder of sent mail, and run SQLite's integrity check on every page. Then name it `profile.vN.db`.
3. Change `profile.db`, in one transaction for each version in between. From v6 the first is v7 ([SQL](../../crates/storage/src/migrate-v7.sql), [ADR-0011](../decisions/ADR-0011-connections.md)).

A failure or crash at any point leaves a usable older profile, and the next unlock tries again. It needs free space for a second copy.

The copy is [deleted](migration-copy.md) at the first unlock after 7 days, or as soon as an account is removed or its password is changed.

**Going back.** Lock Aether, delete `profile.db-wal` and `profile.db-shm`, and copy `profile.vN.db` over `profile.db`. The log mostly remains after a lock, because the interrupts that make a lock fast also stop SQLite from tidying it up. It belongs to the newer file: SQLite could apply it to the old one and damage it. The passphrase and recovery code stay the same.

Everything since the migration is lost that way, including the record of sent mail. Mail that was waiting shows as `unknown`, because it may have been sent since. Aether does not send it until the user decides. A move or deletion that was waiting shows as given up, because the user may have taken it back since. Flags that were waiting are still changed. There is no restore command.
