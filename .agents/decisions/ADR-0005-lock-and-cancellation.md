# ADR-0005 • Lock priority and cancellable providers

2026-12-22. The user approved the [lock and cancellation proposal](../design/lock-and-cancellation.md), including Tokio as a daemon dependency, and asked for its tests to come first. This supersedes the threading section of [ADR-0004](ADR-0004-synthetic-daemon.md). Everything else in ADR-0004 still holds: a synthetic profile only, no live accounts, no automatic unlock and no host changes.

Not covered by this approval: how a submission in flight behaves on lock (decide before backlog F), `cipher_memory_security` and core-dump hardening ([W7](../findings/daemon-review.md)), D-Bus or logind triggers, and final values for the page caps and lock deadline. Those values need measurement first.

Decisions:
- **Network runtime.** One Tokio current-thread runtime per session, on its own thread, with the features `rt`, `sync` and `time`. Account tasks live in a `JoinSet`. Lock cancels them by abort, which drops each future at its next await and closes its sockets. The SQLCipher writer stays on its own std thread and reads the bounded event queue with `blocking_recv`.
- **Lock order.** Set `lock_requested`, join the writer so the store is closed, signal cancel through a `oneshot` (simpler than the proposed `watch`), then wait for the network thread for up to `LOCK_DEADLINE`, 2 s to start with. A timeout replies `error stuck`, and unlock is refused until the old thread exits. Session epochs never overlap.
- **Lock path.** `lock.sock`: connecting is the request, and the daemon never reads from it. It runs on its own thread. One transition mutex serialises lock and unlock, and an epoch counter lets a lock cancel an unlock already in progress.
  - Unlock reads the epoch when its request arrives. A lock that comes later makes the unlock close its new session and fail.
  - A lock waits for at most one KDF, because it needs the transition mutex. In exchange it never replies `locked` while an unpublished store is open.
  - That trade is stricter than the proposal's wording: lock latency now includes one unlock KDF in the worst case.
- **Adapter pages.** Start at 125 changes or 1 MiB, not the proposed 500 or 4 MiB, which T12 measured at up to 2.4 s. This is a contract for future adapters: nothing enforces it yet, and the synthetic providers are far below it. The writer checks `lock_requested` before every event.

**Storage interrupt, added 2026-12-22 with user approval.** Lock calls `Store::interrupter` repeatedly until the writer exits, so a long transaction rolls back instead of delaying the lock. `LOCK_DEADLINE` still covers only the network step. The storage step has no timeout, because replying before the store closes would be false. Remaining limits are in [W2 and W9](../findings/daemon-review.md).

Verification: [T12 and T13](../logs/index.md). Revisit when live adapters arrive, when there are many accounts (one current-thread runtime may then become a bottleneck), or if measurements break the deadline.
