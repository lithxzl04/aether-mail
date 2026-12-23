# Fault injection oracles • planned

|Inject|Observe after restart or reconciliation|
|---|---|
|Duplicate delivery, reordered pages, stale worker|one membership per identity, no cursor regression or cross-account collision|
|Expired token, revoked consent, 429|single refresh, actionable pause or persisted backoff, other account progresses|
|UIDVALIDITY swap, history 404, calendar 410, invalid delta|scoped rebuild retains edits, no stale UID mutation|
|Disconnect during page, kill before and after commit|data and cursor both advance or neither|
|Concurrent flag, label, move and offline delete, partial copy|preserve independent changes, expose conflicts, no broad purge|
|Partial recipient reject, lost final SMTP reply, kill before receipt commit|accepted and unknown recipients excluded from automatic retries|
|Interrupted attachment, malformed nested MIME|no partial publication, bounded failure, no script or remote fetch ([D48](../research/protocol-trials.md#d48--saving-attachments-at-dovecot-and-stalwart))|
|Editor error and simultaneous draft update|both revisions recoverable|
|DST gap, fold, moved exception, stale invitation|correct occurrence identity, no duplicate RSVP|
|Simultaneous buffered bookings and duplicate request|one overlapping hold succeeds, stable receipt on replay, external conflict visible|

## Implemented synthetic coverage

[Recovery tests](../../crates/core/tests/recovery.rs) compare the request snapshot with the current scope and revision, including reset to a previously seen cursor. The fixture drops an unpublished candidate and retries, then rejects replay after publication. The fixture itself supplies atomic replacement, set deduplication and separate pending intent. Those properties need fresh tests against real storage. [Core unit test](../../crates/core/src/lib.rs) covers revision overflow.

## Scripted protocol responses • 2026-12-22

Run `nix develop -c cargo test --locked -p aether-core --test protocols`. [Fixtures](../../crates/core/tests/protocols.rs) exercise [P1 and P4](../research/protocols.md) through real checkpoint transitions.

- IMAP uses a complete UID inventory, including repeated observations and a disconnect before tagged OK. Retain the old view until success. UIDVALIDITY change immediately invalidates the cursor and blocks a pending delete even if its UID reappears. A complete scan detects deletion below the highest UID.
- JMAP uses Email/changes oldState, newState, created, destroyed and hasMoreChanges. Resume at the intermediate state, reject duplicate pages and mismatched oldState. A cannotCalculateChanges response retains local intent and the visible inventory until replacement. Reject stale rebuilds and late errors.

Fixtures model decoded IDs and one pending delete. The tests supply inventory handling and simulate interruption in memory. They do not verify wire parsing, transport, flag merges, Email/get hydration, provider library support or database atomicity. Reuse the scenarios for future adapter contracts.

## T7 • Real storage, synthetic data

[Profile tests](../../crates/storage/tests/profile.rs) cover invalid passphrases, missing wrapper recovery, exclusive lock, ciphertext canaries, scope isolation, replay, interrupted staging, index rebuild, invalid delta rollback, queue conflicts, unknown versions and symlinks. [Abrupt exit](../../crates/storage/src/lib.rs) exits a child process inside an open transaction and verifies committed state and pending work on reopen. This covers process loss only. Still test disk exhaustion, sudden power loss, interrupted wrapper replacement, malicious edits, retention and realistic large rebuilds.

## T8 • Local daemon

[Process test](../../crates/daemon/tests/daemon.rs) exercises private directory and socket modes, duplicate service exclusion, wrong version, oversized and truncated frames, failed unlock, background retry after client exit, encrypted search isolation, graceful lock, forced process termination and locked restart on the stale endpoint. [Backoff test](../../crates/daemon/src/session.rs) checks both jitter bounds and saturation. T10 adds unlock cause replies (wrong passphrase, busy), drop-releases-profile and accept-error classification. Use the [manual lifecycle](../../README.md) for the built binary. No live account, hostile same-UID program, different UID, compositor lock or actual network reconnection was tested.

## T12 • Lock and cancellation

[Session tests](../../crates/daemon/src/session.rs) cover a loopback peer that never answers (locked in time, socket closed) and a provider that blocks the network thread (reported stuck, store already closed). [Vault tests](../../crates/daemon/src/main.rs) cover a lock during unlock, a refused unlock while the old session is stuck, recovery afterwards, and the `locking` status. The [process test](../../crates/daemon/tests/daemon.rs) locks behind 16 stalled control clients.

T13 added a lock in the middle of replacing 3,000 indexed messages. T17 replaces that test, because publishing no longer takes long: a lock 200 ms into cleaning 1,000 replaced rows takes milliseconds, the new inventory is already visible, and a later session finishes the cleanup. Storage unit tests check generations against a random model (scans, abandoned scans, deltas, cleanup), the query plans, and an interrupted FTS5 merge. T19 outbox tests cover a crash at each submission boundary, the retry bound, invalid and conflicting requests, and random histories in which no recipient can receive a message more often than one plus the user's resends. An integration test reopens a profile after the acknowledgement and finds the recipient unknown, with no canary in plaintext on disk. T21 daemon tests run against a scripted loopback SMTP server: mixed RCPT and final replies, replies outside the protocol, a missing server, a lock before content, during the grace period and after it, another account that gets its 354 after the lock, and a process exit at four boundaries. They also check that submissions overtake queued events and that interrupts never lose a known outcome. T23 adds the SMTP transport against a scripted TLS server: implicit TLS and STARTTLS, STARTTLS missing or with injected data, an untrusted certificate and one for another name, both login kinds, refused and temporary login failures, SIZE, 8BITMIME and SMTPUTF8, refusals at each command, and a server that stalls, stays silent or is slow. T24 adds stored accounts: the real binary adds two, and after unlock it connects to loopback listeners with implicit TLS and STARTTLS. The real time limits and live SMTP servers remain untested.

Not covered: a stalled disk, one very large body, cancelling a mailbox mutation (the daemon does not dispatch any yet), DNS or TLS stalls, and live providers. `page_and_publish_commit_time` in the storage tests is an ignored measurement, not a check.

## T29 • Loopback JMAP submission

[Submission tests](../../crates/daemon/src/mailbox/tests/wire/submission.rs) use scripted HTTP with the encrypted outbox. Cases include upload size and origin, Bcc handling, cancellation of one recipient, reuse of an existing draft, storing another one when none is exactly the message, stopping at a draft that was already submitted, rejection, rate limits with and without a specific rejection, failed filing, a lost delivery receipt and matching or missing evidence. The session test locks and reopens the profile with a saved 503 pause, checking that the next message has used no attempts. T21 still covers process termination and lock grace through the same outbox driver. JMAP-specific process termination during readback and live servers remain untested.

## T38 • IMAP without confirmed QRESYNC

Run `cargo test -p aetherd --bin aetherd --locked --offline mailbox::tests::imap` in the Nix shell. The [TLS fixtures](../../crates/daemon/src/mailbox/tests/imap.rs) check an unconfirmed ENABLE, requests for changed flags only, a daily comparison, clock reversal, interrupted comparisons, changes beyond the report limit, and a deletion alongside a split report. A too-short list stays invalid even if a message that arrived after SELECT was removed. The seeded convergence test alternates CONDSTORE alone and unconfirmed QRESYNC across 20 accounts. [D36](../research/protocol-trials.md#d36--dovecot-without-qresync) covers the separate Dovecot trial.

## T39 • Answers the IMAP parser rejects

The [TLS fixtures](../../crates/daemon/src/mailbox/tests/imap.rs) cover the [design](../design/rejected-answers.md) and run with the T38 command. They check that:

- one rejected answer stops nothing, and its message is stored with its subject or a placeholder
- an answer without a certain UID stops the folder and deletes nothing, also if a flag or a quoted subject looks like a UID or an answer
- odd flags in a list are compared, and flags that cannot be read leave the stored ones alone
- a list of flags that may be cut short confirms no write
- a changed flag on a placeholder causes no scan and leaves a queued change queued

In the seeded convergence tests the server sends the parts of a FETCH answer in any order, and about half of the answers are rejected by the library.
