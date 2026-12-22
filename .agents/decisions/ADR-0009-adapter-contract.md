# ADR-0009 • Adapter contract and schema v5

2026-12-22. Accepted. The user approved three proposals from the [adapter contract](../design/provider-interface.md) (backlog C, trial [D27](../research/protocol-trials.md#d27--one-page-contract-over-the-real-store)).

## Decision

1. **The contract as proposed**, for mail over JMAP and IMAP. This includes rule 8: a `notFound` for an ID from the same page is a deletion. It replaces D15's rule to reject the page, which could replay one page forever.
2. **Schema v5 with all five additions.** It refuses v1 to v4 profiles. [ADR-0008](ADR-0008-account-passwords.md) expected the next change to need a migration, because v4 can hold a password. The user chose refusal, so a v4 profile must be created again, accounts included.
3. **One Aether account is one login and one remote account.** Shared JMAP accounts are left out. A server's pause is therefore stored per account.

## Consequences

- Writes, content download, scope discovery and cancellation are in the contract but no trial has run them. Expect amendments when the JMAP adapter is built.
- Supporting shared accounts later moves the pause to a login record, which is another schema change.
- The first schema change after real mail exists must migrate. No migration has been tried yet.
- Still undecided: how a pause ends when its delay is unreadable or far too long. This is needed before live accounts (backlog I).
- Not covered: new dependencies for the adapters. httpdate is approved for the trials only (D26), and jmap-client and imap-next for the daemon need their own approval. On 2026-12-22 the user approved imap-next 0.3.4 as a dev-dependency of the daemon, for its tests only. Production use stays open.

Rollback: revert the schema and API change. v5 profiles are then refused.
