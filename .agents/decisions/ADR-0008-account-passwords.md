# ADR-0008 • Account passwords live in the encrypted profile

2026-12-22. Accepted. The user directed work on accounts and credential storage (backlog H) before ADR-0007 step 4. Asked where passwords should be kept, the user chose the encrypted profile over the desktop keyring, and with it schema v4, which refuses v3 profiles. This replaces the Secret Service proposal in [authentication](../design/authentication.md). [PROJECT §3](../../PROJECT.md) lists Secret Service as a candidate, not a requirement.

## Decision

Passwords are stored in `profile.db`, next to the mail they give access to.

||Encrypted profile (chosen)|Secret Service|
|---|---|---|
|Aether locked|passwords are locked too|readable for as long as the desktop keyring is unlocked|
|Other programs of the same user|need the passphrase, or the memory of a process that refuses ptrace|can generally ask for them over D-Bus while the keyring is unlocked|
|Copy of the profile|contains the passwords, protected by the passphrase|contains only a reference|
|Dependencies|none|D-Bus client packages and a running keyring|
|Sending mail|already needs the unlocked profile|needs both unlocked|

The main cost is that one passphrase protects both mail and passwords. Someone who copies the profile can guess it offline, slowed only by SQLCipher's key derivation. An app password can be revoked at the provider, so prefer one over the main password.

## Scope and consequences

- **Password accounts only** (AUTH PLAIN over TLS). OAuth accounts, which Gmail API and Microsoft access need, wait for the user to decide who owns the OAuth registration. Refresh tokens are expected to go in the profile too.
- **Accounts are edited only while Aether is locked**, by `aetherd account` opening the profile itself. No password crosses the control socket, and its protocol gains no command. A GUI will need another way. **Changed by [ADR-0025](ADR-0025-accounts-in-the-window.md):** the window adds and removes accounts through the control socket, with the passphrase each time.
- **Account ids are never reused.** Ids 1 and 2 stay with the synthetic accounts.
- **Removing an account** deletes its password and its record of sent mail. It is refused while a message has a recipient without a final state.
- **Schema v4 refuses v1 to v3 profiles**, extending the exception for disposable profiles in [ADR-0006](ADR-0006-lock-follow-ups.md). v4 is the first version that can hold a real secret, so the next schema change should assume a migration is needed.
- **Real accounts are still out of bounds** (backlog I). `init` creates a synthetic profile and throws the recovery code away, so a lost passphrase loses everything in it.

Rollback: remove the `account` table and commands. Verified in [T24](../logs/index.md).
