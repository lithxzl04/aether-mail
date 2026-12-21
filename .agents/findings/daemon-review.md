# Pre-expansion daemon review • 2026-12-22

Requested by the [handoff](../handoff.md) before anything beyond [ADR-0004](../decisions/ADR-0004-synthetic-daemon.md). Source review of [main.rs](../../crates/daemon/src/main.rs), [session.rs](../../crates/daemon/src/session.rs) and [profile.rs](../../crates/storage/src/profile.rs) with the T8 tree. Source-verified unless marked. None of these blocks the synthetic trial. W1 and W3 were fixed under [ADR-0005](../decisions/ADR-0005-lock-and-cancellation.md) ([T12](../logs/index.md)). W2 is only partly fixed and still blocks live adapters. W4–6 were fixed on 2026-12-22 after user approval ([T10](../logs/index.md)).

## Provider cancellation

W1 • high confidence. `account` checks `stop` only between fetches. `Session::lock` joins `thread::scope`, so it waits for every worker to return. A synthetic fetch returns at once. A blocking network fetch would hold up lock, stop and status, which share the serial control loop, until the socket times out. Before live adapters each worker needs a cancel path that interrupts I/O in flight, such as `shutdown(2)` on the connection from the writer or an async transport with cancellation. Lock latency must not depend on the provider. Add a test where a fetch hangs and lock must still finish within a deadline.

W2 • high confidence. Lock drains at most 8 queued events, and each one is a synchronous storage transaction. Today that is bounded and small. Large real pages make lock latency grow with page size. Bound the size of the transaction a page can create, or check for a pending lock between chunks. Interrupted chunks must still converge as in [T7](../testing/sync-scenarios.md).

**Partly fixed, T12:** the writer checks for a lock before each event, so a lock waits for at most the current transaction. That transaction is not bounded yet:
- Joining the writer has no timeout. `LOCK_DEADLINE` covers only the network part.
- A page of 500 × 8 KiB took a median of 1.33 s and a maximum of 2.42 s, so the proposed 4 MiB cap misses 2 s. 125 × 8 KiB (1 MiB) took a median of 0.32 s and a maximum of 0.57 s.
- `Page::Complete` publishes a whole scope in one transaction, whatever the page cap. A first publish of 10,000 staged messages took 0.64 s. A rescan also deletes the old rows through the FTS trigger. That was not measured and should cost much more.

Proposed fix, not approved: have `Store` expose rusqlite's `InterruptHandle` and call it on lock. SQLite then rolls back the running transaction, and the page is fetched again after unlock.

## Session lock

W3 • high confidence. `serve` handles one request at a time with a 2 s input deadline per connection. A same-UID client can keep reconnecting and delay a lock without limit. ADR-0004 already notes this risk. The fix becomes required once an automatic lock trigger exists (compositor lock, suspend), because a missed lock is a confidentiality failure. Give lock its own path that never waits behind other requests, and let a lock arriving during unlock win.

W4 • high confidence, low severity. `listener.incoming()` propagates any `accept` error with `?`. A transient error such as EMFILE or ECONNABORTED ends the daemon while unlocked. The process exits without a graceful lock, which is fail-closed. T7 shows storage survives that. Committed work is safe, but the socket is left behind and every account stops. Skip transient accept errors and exit only on fatal ones. **Fixed:** `transient` treats CONNABORTED, INTR, AGAIN, MFILE, NFILE, NOBUFS, NOMEM and PROTO as transient and retries after 100 ms. Other errors still exit. A unit test covers the classification, but no test forces descriptor exhaustion.

W5 • medium confidence. `Session` has no `Drop`. The writer keeps its own sender clone, so its receive loop ends only on `Event::Lock`. Today the only way to drop a session without locking it is process exit. Any future caller that drops a `Session` would leave the store unlocked and running. Before more callers exist, add a `Drop` that sends Lock, or make the type `#[must_use]` and document the contract. **Fixed:** `Drop` runs the same close as `lock`, and a unit test shows a dropped session releases the profile.

## Credential handling

W6 • high confidence. Every unlock error maps to "unlock failed". That covers a wrong passphrase, Busy (another process holds the profile lock), UnsafeProfile and NoCipher. AGENTS.md requires actionable account failures. The storage `Error` variants carry no secrets, so the daemon can report the kind safely. Map them to fixed reply strings. **Fixed:** `unlock_error` maps each kind to a fixed reply, and the controller prints the reason. SQLCipher cannot tell a wrong key from a damaged file, so both share one message. The process test checks the wrong-passphrase and busy cases.

W7 • updated 2026-12-22. Checked locally: in the linked SQLCipher 4.21.0 community build, `PRAGMA cipher_memory_security` returns 0, both before and after keying. Checked in [v4.21.0 sqlcipher.c](https://raw.githubusercontent.com/sqlcipher/sqlcipher/v4.21.0/src/sqlcipher.c) and the [API docs](https://www.zetetic.net/sqlcipher/sqlcipher-api/), first by a research delegate. Correction: an earlier version said the citations had been spot-read, which was not true at the time. The source claims below were then read directly in T12:
- `sqlcipher_cipher_ctx_free` releases key, HMAC key and pass through `sqlcipher_free`, which overwrites them on SQLCipher's private heap. That heap is always mlocked, and this happens whatever the pragma says.
- The passphrase copy is wiped after key derivation unless `store_pass` is set.
- Off has been the default since [4.5.0](https://raw.githubusercontent.com/sqlcipher/sqlcipher/v4.21.0/CHANGELOG.md).

Inferred, not verified: with the pragma off, SQLite's general allocations are not wiped when freed. Those include decrypted page-cache pages, which means plaintext mail can stay in freed heap until it is reused. T12 confirmed that `sqlcipher_mem_free` wipes only when the pragma is on, that `sqlcipher_codec_ctx_free` reaches `sqlcipher_cipher_ctx_free` for both contexts, and that rusqlite 0.44.0 `key()` passes a pointer without copying. No memory dump was inspected.

Remaining options, each needing approval:
- turn on `cipher_memory_security`, which has an unmeasured performance cost on this host
- disable core dumps for the daemon (`RLIMIT_CORE=0` or `PR_SET_DUMPABLE`)

Swap still needs encrypted swap at the host level. Same-UID attackers are out of scope.

W8 • high confidence, accepted. Unlock has no rate limit. A same-UID caller can copy `key.db` and attack it offline, so a socket limit adds nothing. Each attempt runs SQLCipher KDF on the control path, which is another form of W3.

Verified correct: lock acknowledges only after the writer has joined, the `Store` has dropped and the profile flock is released. Queued events after Lock are discarded and refetched, never half-applied. The passphrase never reaches a reply or the process arguments.
