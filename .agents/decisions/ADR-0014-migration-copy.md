# ADR-0014 • The copy a migration keeps

2026-12-23. Accepted. The user approved all three decisions of the [proposal](../design/migration-copy.md) ("i approve").

## Decision

1. **The copy is deleted at the first unlock after 7 days.** Until then it is a way back if the new version turns out to be bad.
2. **It is deleted at once when an account is removed or its password is changed.** If that fails, the change fails too.
3. **Mail that waits in the copy is marked as `unknown`.** After going back, Aether sends none of it until the user decides.

This settles the open point of [ADR-0011](ADR-0011-connections.md) and adds a rule to [ADR-0003](ADR-0003-storage.md) for every later migration.

## Consequences

- After 7 days there is no way back to the older version.
- The 7 days are a judgment, not a measurement.
- After going back, the user has to decide about every waiting message, also about one that was never sent. No command offers that yet.

Rollback: revert the code. A copy that is already deleted does not come back.
