# ADR-0010 • Refused changes and schema v6

2026-12-22. Accepted. After schema v5 the user was asked whether to continue with the daemon step of [ADR-0009](ADR-0009-adapter-contract.md), including a "refused" state and schema v6, and whether to push. The answer was "push it first", which was taken as approval of both, in that order. The user confirmed the daemon step and schema v6 explicitly after they were committed (4a7db49).

## Decision

1. **A change the server certainly refused gets its own state, `refused`, with a reason:** conflict, forbidden, gone, invalid or unsupported. Leaving it uncertain would spend checks on a known outcome and hold up every later change in the folder.
2. **It leaves the queue and stays listed** until the user resolves it.
3. **Unsupported is a refusal, not a failure.** The contract listed it as a failure that keeps the intent. Put back in the queue, such a change would block the folder and be tried at every poll. This also covers a stored change this version cannot read.
4. **Schema v6** refuses v1 to v5 profiles, as ADR-0009 did for v4.

## Consequences

- A later change goes ahead although an earlier one was refused. That is right for flags, which do not depend on each other. Changes that do, such as a move after creating a folder, need a dependency before they are added.
- The status shows only counts. Listing and dismissing refused changes needs a command, which should come with the command that queues changes.

Rollback: revert the change. v6 profiles are then refused.
