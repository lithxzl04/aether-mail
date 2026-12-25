# ADR-0027 • New mail without the wait

2026-12-25. Accepted. The user approved the plan with its four choices, the order of work and a build folder outside the repository for this cloud session ("yes"). The [design](../design/new-mail.md) was written down after that and stays within it.

## Decision

1. **IMAP `IDLE` and the JMAP event source may be used.** This replaces "push" in what [ADR-0011](ADR-0011-connections.md) left out.
2. **What the server sends is only a hint.** It starts an ordinary look and is never stored.
3. **IMAP listens on the connection that syncs,** and only at the inbox. No second login.
4. **JMAP keeps one more request open.** The login goes only where ADR-0011 allows it.
5. **The look every 30 seconds stays.** Making it longer needs numbers and a new decision.
6. **The adapter contract** ([ADR-0009](ADR-0009-adapter-contract.md)) gets the call `listen`.

No new package, no new profile version, and only with `serve --sync`.

## Consequences

- Mail in other IMAP folders still takes up to 30 seconds, for example what a filter on the server files away.
- An opened message without its text needs one round trip more.
- If listening fails, the account works as before and shows nothing.
- The server learns that Aether is running and listening. It already did, from the look every 30 seconds.

Rollback: remove `listen` and its call. Nothing is stored for it.
