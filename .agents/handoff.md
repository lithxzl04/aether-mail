# Handoff • 2026-12-22


[ADR-0005](decisions/ADR-0005-lock-and-cancellation.md) is complete: Tokio network tasks, `lock.sock`, a lock that cancels an unlock in progress, and a lock that interrupts a running storage transaction ([T13](logs/index.md)).

## W9 stopped on its conditions • 2026-12-22

[ADR-0006](decisions/ADR-0006-lock-follow-ups.md) approves implementation only if reuse scans are no slower than reindexing, no cleanup batch exceeds 0.5 s and the model test passes. The [T14 results](design/inventory-replacement.md) fail the batch condition: 755 ms for 25 rows at full ID turnover. Reuse scans pass at 5,000 skewed messages: 1.9 s against 12.4 s with 1% changed, and 12.6 s against 12.1–12.5 s at full turnover, which is within run-to-run noise. The 10,000 uniform case was not rerun with the corrected plans. The user has since waived ADR-0003's migration trial for synthetic v1 profiles.

[T16](design/inventory-replacement.md#t16-cleanup-batches) re-measured cleanup on a noisy host. 10-row batches lower p50 and p95 but not the maximum (666–1428 ms). The slow batches pay for FTS5 merges and WAL checkpoints, which fire at thresholds regardless of batch size. The 0.5 s condition is still not met. Do not start implementation until the user either relaxes that condition or approves a measurement of explicit bounded FTS5 `merge` and PASSIVE checkpoint steps. Either way, test that a lock interrupt stops an FTS5 merge promptly.

## Other storage and daemon work

Decided in ADR-0006:
- core dumps are off ([T15](logs/index.md))
- `cipher_memory_security` is approved for measurement only, not run yet
- a submission in flight on lock gets a short grace period only inside the commit window, a contract for backlog F
- D-Bus triggers are deferred until before backlog I
- verified commits are pre-authorized, with the repo-local noreply identity

Still open: final page caps and lock deadline (they need measurement), a task-claim convention for parallel agents (draft pending user review), backlog F and G. All storage and daemon work through T15 is committed.

Page caps (125 changes or 1 MiB) are a written contract only. Never use real mailboxes or credentials. Keep all untracked sources.

## Protocol research • 2026-12-22

[IMAP trials D9–12](research/protocol-trials.md#d9--imap-reconnect-checkpoint-boundary) are in 40fe46e. [SMTP trials D13–14](research/protocol-trials.md#d14--smtp-loopback-trials) cover partial rejection, cancellation, crash after 250 and bounded retries. Only retry definitively unsent recipients. Preserve unknown outcomes when final acceptance may have occurred. The tests model lock cancellation and use a synthetic file for crash recovery. Encrypted writer integration, daemon lock policy and TLS still need review and approval.

[D15 JMAP loopback](research/protocol-trials.md#d15--jmap-batches-and-download-limits) covers partial batches, replay, expired state and download buffering. All 18 automated protocol tests passed, with the same two cached audit warnings. Run `NO_PROXY=127.0.0.1 cargo test --locked --offline --test jmap` from experiments/protocols in the Nix shell. Avoid running during host benchmarks.

[D16 bounded reads](research/protocol-trials.md#d16--bounded-jmap-response-bodies) reused the existing reqwest package in the isolated tests. All 21 automated protocol tests passed.

[D17 shared accounts](research/protocol-trials.md#d17--shared-accounts-and-small-jmap-limits) tested one-method requests and cross-account rejection. All 24 automated protocol tests passed. Null maxMailboxDepth loses typed Mail settings in jmap-client 0.4.5. Next candidate is session rediscovery with account removal and smaller limits before replay. Production integration, encrypted blob staging and new packages remain outside this trial.

[D18 session rediscovery](research/protocol-trials.md#d18--jmap-session-rediscovery) completed the D17 follow-up. The read model refetches once, checks access again and replays from the original cursor under the new limits. All 26 automated protocol tests passed. Next candidate for backlog C is partial Email/set results and stateMismatch recovery with synthetic pending intent. D18 replay applies only to reads.

[D19 JMAP flag writes](research/protocol-trials.md#d19--jmap-flag-updates-and-partial-results) covers partial Email/set receipts and readback after stateMismatch. All 33 automated protocol tests passed. The pinned builder emits false for keyword removal. Use explicit null in the trial. Next candidate is readback after a lost flag-write reply with a newer local edit. Keep unknown effects out of automatic replay.

[D20 flag readback](research/protocol-trials.md#d20--flag-readback-after-a-lost-reply) covered edits queued after a truncated Email/set reply. All 35 automated protocol tests passed. Only a matching requested revision can be settled. A later edit needs a separate observation. Next candidate for backlog C is bounded reconciliation when the flag stays uncertain, including rate limits and a visible stop condition.
