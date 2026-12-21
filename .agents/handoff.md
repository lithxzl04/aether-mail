# Handoff • 2026-12-22

[ADR-0005](decisions/ADR-0005-lock-and-cancellation.md) is implemented and verified ([T12](logs/index.md)): Tokio network tasks, `lock.sock`, and a lock that cancels an unlock in progress.

Next, needs approval: finish [W2](findings/daemon-review.md). The writer join has no timeout, and publishing a scope is one transaction that grows with the mailbox. The recommended fix is to expose rusqlite's `InterruptHandle` from `Store` and call it on lock. That adds to the storage crate's public interface. Test it with a lock during a large publish, and measure a rescan over an existing inventory, which T12 did not.

Also open, each needing approval:
- W7 hardening: `cipher_memory_security` and core dumps
- D-Bus lock triggers
- how a submission in flight behaves on lock, before backlog F
- backlog C adapter contracts, F submission, G UI comparison

Page caps (125 changes or 1 MiB) are a written contract only. Never use real mailboxes or credentials. Keep all untracked sources. Nothing is committed: the repo has no commits.
