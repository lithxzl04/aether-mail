# Handoff • 2026-12-22

[ADR-0005](decisions/ADR-0005-lock-and-cancellation.md) is implemented and verified ([T12](logs/index.md)): Tokio network tasks, `lock.sock`, and a lock that cancels an unlock in progress.

Next, needs approval: finish [W2](findings/daemon-review.md). The writer join has no timeout, and publishing a scope is one transaction that grows with the mailbox. The recommended fix is to expose rusqlite's `InterruptHandle` from `Store` and call it on lock. That adds to the storage crate's public interface. Test it with a lock during a large publish, and measure a rescan over an existing inventory, which T12 did not.

Also open, each needing approval:
- W7 hardening: `cipher_memory_security` and core dumps
- D-Bus lock triggers
- how a submission in flight behaves on lock, before backlog F
- backlog C adapter contracts, F submission, G UI comparison

Page caps (125 changes or 1 MiB) are a written contract only. Never use real mailboxes or credentials. Keep all untracked sources.

## Protocol research paused • 2026-12-22

[IMAP trials D9–12](research/protocol-trials.md#d9--imap-reconnect-checkpoint-boundary) are in 40fe46e. [SMTP trials D13–14](research/protocol-trials.md#d14--smtp-loopback-trials) cover partial rejection, cancellation, crash after 250 and bounded retries. Only retry definitively unsent recipients. Preserve unknown outcomes when final acceptance may have occurred. The tests model lock cancellation and use a synthetic file for crash recovery. Encrypted writer integration, daemon lock policy and TLS still need review and approval.

All 16 automated protocol tests passed. Formatting and Clippy passed. Audit flagged the existing chrono and pin-utils maintenance warnings. From experiments/protocols in the Nix shell, run `cargo test --locked --offline --test smtp` to repeat the loopback cases.

When research resumes, the proposed next topic is JMAP batching, partial method errors and recovery after invalidated state. Start from [D7](research/protocol-trials.md#d7--recovery-evidence-and-recommendation). Check git status and the storage handoff first. Parallel work on writer interruption and inventory replacement may be ahead of the committed baseline.
