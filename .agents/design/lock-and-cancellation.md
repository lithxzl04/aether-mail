# Lock and cancellation • proposal, 2026-12-22

Approved and implemented 2026-12-22 for synthetic providers. [ADR-0005](../decisions/ADR-0005-lock-and-cancellation.md) records where the code differs from this text, and wins where they disagree. This answers [W1–3](../findings/daemon-review.md) and is a prerequisite for live adapters (backlog I) and any automatic lock trigger. The §5 questions other than Tokio are still open.

## 1 • What "locked" promises

The `locked` reply means all of the following:
- the `Store` is dropped, which closes SQLCipher and releases the profile flock
- credentials held by the session are dropped (they are `Zeroizing`)
- no new network request will start under that session
- every network task of the session has finished

The reply does not mean SQLCipher's freed heap was wiped. Per W7, SQLCipher wipes its key material on close, but freed decrypted pages may remain unless `cipher_memory_security` is on.

Lock must not depend on provider behaviour. The lock deadline is the most a lock may take before the daemon declares the session stuck (§4). The deadline is the same in tests and in normal use. Measure on this host before fixing a number. Start with 2 s.

## 2 • Lock path (W3)

Add a second endpoint, `lock.sock`, next to `control.sock`, in the same private directory with the same peer UID check. The connection itself is the request: the server never reads from it, so a client cannot stall it. A dedicated thread accepts connections, runs `request_lock()`, writes `locked` or `stuck`, and closes. Future internal triggers call the same `request_lock()`, for example logind `Lock` or `PrepareForSleep`, which need separate approval for D-Bus.

This adds no new attack surface. Any same-UID process can already send LOCK, and locking only closes things.

Coordination, all in the daemon:
- `epoch: AtomicU64`. Every lock request increments it.
- `slot: Mutex<Option<Session>>`. It is only held to take, insert or clone a handle, never during KDF, joins or replies.
- Lock: increment `epoch`, take the slot, then lock the taken session outside the mutex.
- Unlock: read `epoch`, run KDF and open the store without the mutex, then take the mutex. If `epoch` changed, close the new session and reply `error locked during unlock`. Otherwise publish it. Because the comparison happens under the same mutex lock uses, no interleaving can leave a session unlocked after a lock was acknowledged.
- Status clones a request sender under the mutex and waits without holding it.

Alternatives rejected:
- Threads per control connection with a cap. A few stalled clients still fill the cap, so lock would still need priority.
- Only D-Bus. It needs the bus and a new dependency, and does not help CLI or scripted locks.
- Lock bytes inside the existing serial framing. That is the current W3 problem.

## 3 • Writer priority and bounded transactions (W2)

- The writer checks `lock_requested` (an `AtomicBool` shared with the session handle) before every event. A pending lock skips queued events. They are refetched later, as today.
- Adapters bound each page before it reaches the writer, starting at 500 changes or 4 MiB of bodies, whichever comes first. Measure before fixing these. Full scans already page through `Page::More` with staged rows ([storage behaviour](sync-engine.md)), so no storage change is needed.
- JMAP: request `maxChanges` at the cap. `hasMoreChanges` pages natively ([D5](../research/protocol-trials.md)).
- IMAP: a CONDSTORE or QRESYNC change set larger than the cap cannot be paged as one Delta, because `apply` advances the cursor. Either fetch it in UID ranges with the modseq cursor held until the last range, which needs a staged-delta storage API and is a storage interface change, or fall back to `Page::Reset` and a `More` rescan. The fallback is recommended first because it already exists and is tested. Measure rescan cost before deciding.
- **Wrong, see [W2](../findings/daemon-review.md):** publishing a scope is one transaction that the page cap does not bound, and 4 MiB pages miss the deadline. Lock now interrupts the transaction instead. Original text: Worst-case lock latency becomes one capped transaction plus close. Measure it with the cap and a full 8-event queue on this host.

## 4 • Provider cancellation (W1)

The candidate libraries are async: imap-next and async-imap run on Tokio, and jmap-client uses reqwest ([D3–7](../research/protocol-trials.md)). So run network work on one Tokio current-thread runtime in a dedicated thread. This fits the dual-core target. Keep the SQLCipher writer on its own std thread, which is unchanged.

- Each session owns a `tokio::sync::watch` cancel signal and a `JoinSet` of account tasks. Every network await sits inside `select!` against cancel. A cancelled future is dropped, which closes the TLS socket. [D7](../research/protocol-trials.md) found no safe reuse after mid-command cancellation, so a cancelled connection is always discarded, never reused.
- Account tasks send to the writer through a bounded `tokio::sync::mpsc`. The writer uses `blocking_recv`. Backpressure is unchanged.
- Lock order: set `lock_requested`, writer closes the store, cancel is signalled, `JoinSet` drains within the deadline, credentials are dropped, reply. The store closes before waiting on the network, so confidentiality does not depend on providers.
- A blocking DNS lookup (`spawn_blocking` getaddrinfo) cannot be cancelled. Its thread holds only a hostname, and its result is discarded.
- If tasks do not finish by the deadline, reply `stuck` instead of `locked`. Keep the session marked as draining in status, and refuse the next unlock until the tasks exit. This keeps "session epochs never overlap" true without trusting abort timing.
- Mutations: cancelling after a request may have reached the server makes the outcome unknown. That case is already committed as uncertain before dispatch by `claim` ([storage behaviour](sync-engine.md)), and is never replayed automatically.

Rejected: std threads with blocking sockets and `shutdown(2)` cancel handles. That works for raw TCP but does not fit the async candidate libraries, and would mean writing TLS and HTTP plumbing ourselves.

## 5 • Approvals needed and open questions

1. **Tokio dependency (major).** Tokio 1.55 is already locked in experiments/protocols. Audit history is in [S70](../research/rust-ecosystem.md). Use only the `rt`, `sync`, `time` and `macros` features. tokio-util is not needed, because `watch` covers cancellation.
2. **Submission during lock.** This is a user decision. Cancelling an in-flight SMTP or EmailSubmission leaves an unknown outcome that the user must resolve, which is bad if the screen locks right after Send. Options: (a) cancel immediately, (b) give submissions a grace period inside the lock deadline, (c) let submissions finish but report `locked` only after. (b) is recommended. It is not needed until backlog F.
3. **Cap values and the lock deadline.** These need measurement on this host before they go into an ADR.
4. **Automatic triggers.** logind or compositor lock via D-Bus is a separate approval: it needs a host-integration dependency such as zbus.

## 6 • Tests, all synthetic and loopback only

- Hanging provider: a loopback TCP listener accepts and never replies. Lock returns `locked` within the deadline, and `Store::unlock` succeeds right away.
- A provider that ignores cancellation (a task blocked outside `select!`) makes lock reply `stuck`, makes unlock get refused, and recovers once the task exits.
- Lock storm: 16 stalled clients connect to `control.sock`, and a `lock.sock` request still finishes within the deadline.
- Lock during unlock, with a slow KDF: unlock replies `error locked during unlock`, status is `locked`, and the profile is reopenable.
- With 8 queued maximum-size pages, measure lock latency (`lock_requested` set to reply) as median and max over 20 runs on this host. Record it as a measurement, not a claim.
- A lock with an uncertain mutation in flight leaves the intent uncertain, and it is not dispatched after the next unlock.
