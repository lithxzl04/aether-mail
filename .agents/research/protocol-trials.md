# Protocol dependency trials • 2026-12-22

Scope authorized after T3. [Test source](../../experiments/protocols/tests/trials.rs), [exact resolution](../../experiments/protocols/Cargo.lock), [reference scenarios](../testing/sync-scenarios.md). High confidence for inspected release paths and the exact experiments only. Recommendations are provisional. No library has been adopted.

## D3 • Cost and maintenance

Linux x86_64, Rust 1.99.1. From the isolated workspace run `cargo tree --locked -p NAME --prefix none -e normal --no-dedupe | sort -u | wc -l`. Counts include the root and reflect unified features. They overlap and exclude build dependencies. Cargo metadata reports MIT OR Apache-2.0 for the direct protocol candidates in this table. No full native or transitive license clearance.

|Candidate|Declared minimum Rust|Distinct normal package lines|
|---|---|---:|
|async-imap 0.12.0|1.88|46|
|imap-next 0.3.4|1.85|35|
|io-email 0.1.0 with IMAP|1.87|56|
|jmap-client 0.4.5|unspecified|116|

All are pre-1.0. [S74–77](references.md) records release history. [io-email](https://crates.io/crates/io-email/0.1.0) and [io-imap](https://crates.io/crates/io-imap/0.1.0) were assessed separately from email-lib. Both imap-next and io-imap resolve imap-codec 2.0.0-alpha.10 and imap-types 2.0.0-alpha.8. Retest feature combinations and wire behavior at every upgrade.

Cargo audit found unmaintained [chrono 0.4.46](https://rustsec.org/advisories/RUSTSEC-2026-0543.html) on every path and [pin-utils 0.1.1](https://rustsec.org/advisories/RUSTSEC-2026-0441.html) via async-imap. Cargo tree -i verified both paths. Recheck maintenance and patched alternatives before adoption. Selecting ring on jmap-client also enabled AWS-LC through reqwest 0.13.5. Using aws_lc_rs instead eliminated the extra active ring path and reduced the JMAP count from 118. Review native build cost before committing.

## D4 • IMAP source evidence

- [async-imap client](https://docs.rs/crate/async-imap/0.12.0/source/src/client.rs) exposes select_condstore, uid_search and idle. [IDLE handle](https://docs.rs/crate/async-imap/0.12.0/source/src/extensions/idle.rs) exposes wait interruption and done. No dedicated QRESYNC path found in this release's src search even though imap-proto 0.17.0 recognizes VANISHED. [Stream buffer](https://docs.rs/crate/async-imap/0.12.0/source/src/imap_stream.rs) MAX_CAPACITY is 512 MiB. This is a ceiling, not reserved RAM. Bound traffic separately.
- [imap-next client](https://docs.rs/crate/imap-next/0.3.4/source/src/client.rs) separates command handles and response events. Options defaults to 100 MiB per response. Override it, limit total queued bytes and correlate tagged completions. The application owns network deadlines, TLS and reconnect. Cancelling a local request does not undo a server command.
- [email-lib 0.27.0 watcher](https://docs.rs/crate/email-lib/0.27.0/source/src/email/envelope/watch/imap.rs) lines 44–72 retains a map and fetches all envelopes after wake. [IMAP module](https://docs.rs/crate/email-lib/0.27.0/source/src/imap/mod.rs) lines 538–556 requests DONE on shutdown. Source-only review of checksum-verified archive. Avoid this full scan loop for routine sync.
- [io-imap watcher](https://docs.rs/crate/io-imap/0.1.0/source/src/watch.rs) requires QRESYNC and seeds a UID/flag shadow. Shutdown is checked on coroutine resume, so the caller must wake blocked I/O. Initial SELECT records UIDVALIDITY. SelectQresync passes results to compute_deltas without an explicit epoch check. Test this before trusting deltas.

## D5 • JMAP source evidence

[ChangesResponse](https://docs.rs/crate/jmap-client/0.4.5/source/src/core/changes.rs) exposes account, old/new state, pagination and changed IDs. [MethodError](https://docs.rs/crate/jmap-client/0.4.5/source/src/core/error.rs) distinguishes cannotCalculateChanges. [Client](https://docs.rs/crate/jmap-client/0.4.5/source/src/client.rs) supports timeouts and buffers responses. [Download](https://docs.rs/crate/jmap-client/0.4.5/source/src/blob/download.rs) returns a Vec. Require a bounded streaming attachment path. A timed-out submission remains uncertain. [io-jmap 0.1.0](https://docs.rs/crate/io-jmap/0.1.0/source/src/rfc8620/changes.rs) exposes new state and changes but its output omits old state and account. Verify binding separately if considering that abstraction.

## D6 • Failed build and scope limits

The first io-email 0.1.0 build with defaults off and imap + jmap failed E0432. [envelope/jmap/diff.rs line 7](https://docs.rs/crate/io-email/0.1.0/source/src/envelope/jmap/diff.rs) imports io_jmap::client::JmapClientStdError while that module requires client. This combination resolved 91 normal package lines. Narrowed this candidate to IMAP only and retained the separate jmap-client evaluation. Try a client-enabled build before concluding whether the larger Pimalaya JMAP stack is suitable.

Distinguish the watcher from [io-email's client diff path](https://docs.rs/crate/io-email/0.1.0/source/src/imap/client.rs) lines 417–425, which explicitly compares returned UIDVALIDITY with cached validity. That client path was reviewed only. Missing UIDVALIDITY falls back to cached validity and warrants a separate fail-closed test.

## D7 • Recovery evidence and recommendation

High confidence for [scripted cases](../../experiments/protocols/tests/trials.rs), moderate for the shortlist.

1. Trial **imap-next** first for a later adapter. With ext_condstore_qresync it reassembled a fragmented VANISHED (EARLIER), rejected a response above the configured 64-byte test cap, and emitted DONE after IDLE acceptance. The test driver waited for the tagged status. Actual mailbox reconciliation, TLS, authentication, tagging and retries still belong to the adapter. Require full SELECT QRESYNC and UID fallback scripts before adopting.
2. Keep **async-imap** as the simpler fallback. A Tokio duplex script obtained UIDVALIDITY 42 and HIGHESTMODSEQ 9 from CONDSTORE and returned UIDs 3 and 7. Withholding tagged completion made the caller's 50 ms deadline expire. Dropping the session caused peer EOF. No guarantee of safe reuse after mid-command cancellation. Reconnect and replay only safe reads.
3. Avoid relying on **io-imap 0.1.0 ImapMailboxWatch** for identity. Test pimalaya_watcher_reuses_initial_epoch_after_uidvalidity_change drives ENABLE, SELECT, FETCH, IDLE and DONE. After a resync returned epoch 43, the next request still used 42. This characterizes stale state in the watcher, not a demonstration of data loss. Aether must quarantine old UID actions on reset. Recheck upstream before reconsideration. Also verified missing QRESYNC rejection, UID zero rejection, and io-email checkpoint roundtrip with a 64-bit modseq and truncated input rejection.
4. Trial **jmap-client** for typed method results. Two decoded Email/changes pages advance the actual core checkpoint from s1 to s3, reject stale snapshots, and yield B and D as in the existing fixture. Decoded cannotCalculateChanges triggers a local reset. The harness supplies account, state and deduplication checks. No live provider, SMTP or production traffic. Test HTTP batching, partial errors, attachment limits and OAuth redirects before adoption.

The JMAP loopback discovery server sent HTTP 200 and only one of 32 advertised body bytes. ClientBuilder timeout of one second produced a typed transport timeout and the peer observed EOF within five seconds. This covers stalled discovery, not mutation cancellation.

## D8 • Fixture process measurements

2026-12-22 • [T4](../logs/index.md), high confidence on this i5-4300U host, low transferability. GNU time 1.10 -f %M on the same 24,302,664 byte unoptimized test executable with debug information disabled. Five fresh processes per substring filter, --test-threads=1. Peak RSS in KiB, median (range).

|Filter|Peak RSS|
|---|---:|
|no_matching_test|5224 (5124–5340)|
|async_imap|9592 (9424–9680)|
|imap_next|7200 (6888–7280)|
|pimalaya|8480 (8308–8640)|
|jmap_|11292 (11120–11364)|

These measure the harness and different workloads, including Tokio and loopback HTTP in some cases. Do not rank library efficiency from these figures. Repeat with equal mailbox sizes, TLS and realistic concurrent connections before setting budgets.
