# ADR-0025 • Accounts are added and removed in the window

2026-12-24. Accepted. The user approved the plan, including the change to [ADR-0008](ADR-0008-account-passwords.md).

## Decision

1. **An account password may cross `control.sock`, together with the passphrase of the profile.** This replaces "no password crosses the control socket, and its protocol gains no command" in ADR-0008. Every change needs the passphrase again.
2. **`mail.sock` gets nothing of this.** It serves every program of the user while Aether is unlocked ([ADR-0018](ADR-0018-reading-mail.md)).
3. **The daemon locks, changes and unlocks in one request.** A screen lock meanwhile always comes last.
4. **The window shows the state of every account,** such as a refused login.

The [design](../design/accounts-in-the-window.md) has the comparison and the protocol. No new package and no new profile version.

## Consequences

- A program that knows the passphrase could already read every account password from the profile. The new commands give it nothing more.
- A program without the passphrase can now test guesses while Aether is unlocked. Before, it could do the same after a lock, which needs no permission either. Each guess costs the key derivation.
- The passphrase and the account password are in the window's memory while the form is open. The window refuses ptrace and core dumps, as before.
- Removing an account deletes its mail on this computer and changes that were not sent. The mail at the server stays.
- A second account at a real provider still needs its own approval ([ADR-0024](ADR-0024-first-hosted-account.md)).

Rollback: remove both commands and the two pages. The profile does not change.
