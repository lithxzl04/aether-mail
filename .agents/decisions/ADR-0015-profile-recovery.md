# ADR-0015 • A real profile with a recovery code

2026-12-23. Accepted. The user approved all three decisions of the [proposal](../design/profile-recovery.md) ("i approve").

## Decision

1. **A profile counts only after its recovery code was typed back.** `aetherd init` prints the code, `aetherd confirm` opens the new profile with it, and only then do other commands see the profile. `aetherd recover` sets a new passphrase with the code.
2. **The code is 64 characters in groups of four,** not words. It is the same key as before, only shown differently.
3. **The real profile is stored in `aether/profile`.** The two invented accounts run only with `aetherd serve --synthetic`.

This ends the synthetic profile of [ADR-0004](ADR-0004-synthetic-daemon.md). Its invented accounts stay for tests.

## Consequences

- A synthetic profile in `aether-synthetic-v1` is no longer opened. Nothing deletes it.
- Setting up a profile takes two commands.
- A code cannot be withdrawn without a new key for the whole profile, which nothing makes yet.
- No approval of real accounts. Locking with the desktop session comes first.

Rollback: revert the code and rename the folder to `aether-synthetic-v1`. The files are the same.
