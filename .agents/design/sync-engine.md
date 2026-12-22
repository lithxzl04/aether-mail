# Synchronization proposal

Evidence [P1–6](../research/protocols.md), [Y1–2](../research/synchronization.md), [V1–4](../research/providers.md).

1. Acquire single service ownership. Start supervised workers independently. Prioritize recent/unread and foreground requests with aging for older pages. Bound global and account bytes, outstanding tasks and writer batches. Stop fetching when queues fill.
2. Load durable remote base plus local overlay. Persist command UUID, dependencies, base version, optimistic change and revision atomically before acknowledgment. Deduplicate reconnects by UUID. Never await network inside a write transaction.
3. Negotiate capabilities. Capture start watermark where possible, scan pages and catch up changes since that watermark. Otherwise repeat reconciliation to close scan races. Treat push and IDLE as hints with periodic polling. Fetch attachments only on demand.
4. Apply each page idempotently with its continuation and change revision in one transaction after checking expected epoch and previous cursor. Only promote terminal checkpoint after full coverage. Ignore stale worker responses. On invalid state build shadow generation, retain overlays and old visible base until swap. Only infer absence in completed authoritative scope. Never retarget stale UIDs by subject or Message-ID alone.
5. Drain ready intents serially per target. Rebase independent flag deltas. Preserve conflicting draft versions. Pause delete versus edit or uncertain move for resolution. For copy then delete verify destination mapping first, avoid broad EXPUNGE. Confirm success or reconcile partial effects per item. Keep tombstones until dependencies clear.
6. Retry safe transient failures with capped full jitter, persisted due time and provider delay floor. Refresh once per account, then require consent. Expose last success, backlog age, rate limit, unresolved items and redacted reason. Reconnect triggers reconciliation before reclaiming expired leases.

## Submission exception
Persist frozen bytes and recipient ledger before network. Mark potentially accepted durably before terminating DATA or equivalent provider request. If transport hides phases mark uncertain before entering it. Persist final acceptance before clearing queue. Crash or lost response in this window means unknown, even if local transaction rolled back. Never replay automatically. Seek provider evidence, show uncertainty and require informed user action. A Sent copy or Message-ID alone cannot guarantee delivery. Retry only definitively unsent recipients. Test each boundary in [scenarios](../testing/sync-scenarios.md).

## Implemented subset • 2026-12-22

[Checkpoint::advance](../../crates/core/src/lib.rs) returns a candidate for one scope. The caller must compare against current state within the write transaction, use the original request snapshot and persist the new revision even when the cursor is unchanged. None denotes invalidation. Never recreate the same scope at revision zero while old responses may arrive. Keep continuation tokens, provider epoch and complete coverage checks in the future storage and adapter work. No cursor logging or network access in core.

## Storage behavior • 2026-12-22

[Store](../../crates/storage/src/sync.rs) restores checkpoints by scope. Read checkpoint and continuation together on the single storage thread. Page::Reset starts a new generation, abandons interrupted staging without deleting it, demotes pending intents and invalidates outstanding requests. More commits a bounded caller-supplied inventory page with a continuation, reusing rows whose text and marks are unchanged. Complete commits the final page and publishes by moving the scope's visible generation. `Store::clean` later removes replaced rows in short batches ([W9](inventory-replacement.md)). Delta requires a current cursor. No network I/O inside transactions. Caller must guarantee complete coverage and supply correct provider epochs. Search returns up to 100 matching IDs in one scope. Publication takes milliseconds ([T17](../logs/index.md)). Cleanup cost is in [T16](inventory-replacement.md#t16-cleanup-batches). FTS rebuild cost is unmeasured.

Enqueue deduplicates identical account/ID requests and rejects conflicting payloads. A stale base or invalid cursor blocks dispatch. Claim selects FIFO per scope and commits uncertainty before returning the operation. Inspect outstanding after restart. Release a claim only if the write never left. Resolve only after confirmation or explicit user resolution. Pending work cannot bypass an uncertain or blocked head. No automatic retries, remote execution, conflict UI, recipient ledger or draft management yet.

## Synthetic service • 2026-12-22

Threading and lock order are superseded by [ADR-0005](../decisions/ADR-0005-lock-and-cancellation.md): account workers are now Tokio tasks on one network thread.

[Session](../../crates/daemon/src/session.rs) starts two providers per unlock. Both use folder 1 and message ID 1 in distinct accounts. The second simulates ConnectionReset twice. Retry uses equal jitter in the upper half of an exponential interval capped at 60 seconds, with the lower bound if OS entropy is unavailable. Success resets failures and schedules polling after 30 seconds. Workers report snapshots or retry states to the storage owner, never credentials. Synthetic snapshots use one stable cursor. Matching state is a no-op and unexpected state is preserved. Status displays local revisions. Retry timers are session-local. No real network, rate-limit response or intent dispatch is attempted. Outgoing mail has its own tasks and retry schedule ([outgoing mail](submission.md#step-2-implemented--t21--2026-12-22)).
