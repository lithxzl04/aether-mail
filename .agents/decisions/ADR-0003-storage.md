# ADR-0003 • Encrypted profile storage

2026-12-22. The user directed continuation after the explicit proposal to implement encrypted storage with master-passphrase unlock, offline recovery, atomic checkpoints and persistent operation queues. [ADR-0002](ADR-0002-encryption.md) mandates application encryption. This entry records implementation choices within that scope. No unattended unlocking, deployment, live-provider use or external recovery service authorized.

[Evidence E2–7](../research/encrypted-storage.md). Use external Nix SQLCipher and rusqlite for a blocking service library. Keep a small separate SQLCipher key database to avoid introducing another wrapping format. Protect it with a passphrase. A random per-profile secret opens the main database and serves as the offline recovery code. Losing the code plus passphrase or key file can lose data. Recovery replaces the passphrase wrapper only. Old wrapper copies and the recovery code remain effective until data-key rotation. One key protects all accounts in a profile.

Use exclusive process ownership and SQLite transactions. Separate cursor invalidation from incremental changes and complete inventory publication. Preserve unknown remote outcomes across restarts. Keep protocol payloads opaque. See [implementation](../design/encrypted-storage.md) and [verification](../logs/index.md).

Schema v1 is the first version. Reject unknown versions. No downgrade or destructive migration. A future change requires a verified backup, migration and restore trial. Exception in [ADR-0006](ADR-0006-lock-follow-ups.md): disposable synthetic v1 profiles may be refused instead, until any profile can hold real mail. Review performance, security and retention before real mail.
