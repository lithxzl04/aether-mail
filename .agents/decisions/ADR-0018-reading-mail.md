# ADR-0018 • How the window reads mail

2026-12-23. Accepted. The user decided the three questions of the [proposal](../design/reading-mail.md). The first two follow the recommendation, the third does not.

## Decision

1. **The profile stores sender, subject, time received and mailboxes** (schema v8). A v7 profile is changed in one transaction. Its synced mail is deleted and fetched again.
2. **A second socket, `mail.sock`, answers questions about mail** from a second, read-only connection to the profile.
3. **Any program of the user may read mail while Aether is unlocked.** The socket checks the user, as the control socket does, and asks for no passphrase. The proposal had recommended to ask for it on every connection.

## Consequences

- Until now no other program could get mail out of the daemon. From now on every program that runs as the user can read all of it while Aether is unlocked. Locking ends that at once.
- Closing and opening the window needs no passphrase. Unlocking stays with the control socket.
- An older `aetherd` refuses a changed profile, and no copy is kept.
- The adapter contract grows: a message comes with sender, subject and time, and an account names its mailboxes and their roles.

Rollback: before real accounts, a new profile. The socket can be removed without touching the profile. Asking for the passphrase can be added later without a change to the profile.
