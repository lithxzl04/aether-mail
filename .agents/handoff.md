# Handoff • 2026-12-22

[ADR-0005](decisions/ADR-0005-lock-and-cancellation.md) is complete: Tokio network tasks, `lock.sock`, a lock that cancels an unlock in progress, and a lock that interrupts a running storage transaction ([T13](logs/index.md)).

## W9 review ready • 2026-12-22

The approved [design and measurement](design/inventory-replacement.md) is complete. [T14](logs/index.md) covers the corrected experiment. W9 still blocks live adapters. Obtain explicit approval for implementation and a schema version decision. ADR-0003 requires verified backup, migration and restore testing. Refusing disposable v1 profiles instead requires an explicit exception. No application changes in T14.

Keep the untracked proposal and experiments/storage/tests/replace.rs. T13 daemon and storage changes remain unstaged. Protocol research is staged separately, including part of this handoff. Do not mix these changes or commit without authorization.

## Other storage and daemon work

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
