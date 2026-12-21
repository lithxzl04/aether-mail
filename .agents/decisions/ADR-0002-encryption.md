# ADR-0002 • Application-managed encryption at rest

Accepted 2026-12-22. The user selected application-level encryption before storage implementation. This supersedes the open confidentiality baseline in the architecture proposal.

Aether must protect locally persisted private data even when the filesystem is readable. Permissions and volume encryption remain useful additional controls. Include mail, calendar, account metadata, drafts, pending actions, attachments, search indexes, journals, WAL, temporary exports and application-managed backups in the design review. Do not leave a usable plaintext key beside ciphertext. External editors and user exports cross this boundary and require an explicit policy.

This decision covers data at rest. It provides no protection against a compromised unlocked process and makes no end-to-end mail encryption promise. Losing keys could lose unsent work. Decide key custody, recovery, rotation, metadata leakage and locked-session background behavior before selecting a library. No silent plaintext fallback. Do not authorize unattended unlocking by implication.

Before real data, test wrong and missing keys, crash recovery, backups, rekey interruption, and plaintext leakage using synthetic canaries across DB sidecars, cache and search. No encryption implementation or storage dependency selected here.
