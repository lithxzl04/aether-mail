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

## D9 • IMAP reconnect checkpoint boundary

2026-12-22. Standards review for the next synthetic imap-next trial. D7 verifies fragmented VANISHED parsing. The missing check is whether a disconnect after the server advertises a newer HIGHESTMODSEQ can cause the client to skip the remaining changes on reconnect.

In the RFC example, HIGHESTMODSEQ precedes VANISHED and flag updates. The tagged SELECT completion follows them. Supplying a known UID set also allows the server to restrict those reports to the supplied messages. Successful selection alone therefore does not establish coverage of newly arrived messages outside that set. A selected mailbox can also report NOMODSEQ despite server support for CONDSTORE. [RFC 7162 §3.2.5](https://www.rfc-editor.org/rfc/rfc7162.html#section-3.2.5) and [§3.1.2.2](https://www.rfc-editor.org/rfc/rfc7162.html#section-3.1.2.2).

Proposed acceptance cases for the mock server, starting from epoch 42 and committed mod-sequence 9:

| Server script | Observable pass condition |
|---|---|
| Announce 12, report one expunge, then disconnect before the tagged SELECT result. | Reopen from 9. Replay the expunge plus a flag change and verify both survive restart before accepting 12. |
| Accept a SELECT restricted to known UIDs and add a message outside that set. | Discover and persist the new UID before declaring the inventory current. |
| Return epoch 43 with a UID also present in epoch 42. | Rebuild under 43. An offline edit for the old UID remains identifiable and never targets its namesake. |
| Return NOMODSEQ for epoch 42. | Reconcile by UID and flags. Subsequent requests on this selection omit CHANGEDSINCE. |

Include a replay spanning two [ADR-0005](../decisions/ADR-0005-lock-and-cancellation.md) pages. Interrupt after the first page and inspect the durable checkpoint. Publishing the mailbox-wide value of 12 there would skip the second page. High confidence in wire semantics. Adapter behavior and bounded recovery remain unmeasured.

### D9 follow-up • 2026-12-22

[In-memory wire tests](../../experiments/protocols/tests/reconnect.rs) passed 2/2 with imap-next 0.3.4, imap-codec 2.0.0-alpha.10 and imap-types 2.0.0-alpha.8. The client emitted SELECT with epoch 42 and cursor 9. It exposed 12 and VANISHED (EARLIER) before requesting more bytes. Dropping that client and explicitly starting another from 9 produced the same prefix, then FETCH and matching tagged OK. A separate response exposed epoch 43 and NOMODSEQ as typed codes.

High confidence for these parser events. The harness supplies the old cursor and assumes ENABLE succeeded. Still open are durable checkpoint selection after interruption, UID reconciliation, fallback commands and page limits. The full offline suite build was interrupted during dependency compilation. The focused run used nix develop . and cargo test --offline with a temporary manifest pointing at this test, seeded from the protocol lockfile with only its imap-next dependency line. To rerun in the full workspace use cargo test --locked --test reconnect from experiments/protocols.

## D10 • Bounding UID fallback

2026-12-22. [Parser probes](../../experiments/protocols/tests/reconnect.rs) passed 4/4 including D9 with the same isolated manifest and cargo test --locked --offline. At a 64-byte response limit, imap-next 0.3.4 accepted 126 individual FETCH replies followed by tagged OK. One SEARCH reply containing just ten sparse UIDs exceeded that limit and raised ResponseTooLong. High confidence for these synthetic inputs. The harness feeds one FETCH at a time and measures neither peak memory nor server behavior.

**Proposed fallback.** Count decoded changes and bytes independently of parser limits. Stage up to 125 changes or 1 MiB per page with backpressure. On parser error discard incomplete coverage even if a tagged OK follows. Keep the last published inventory until all ranges succeed. [W9](../findings/daemon-review.md) still blocks efficient publication.

For new arrivals, capture UIDNEXT at selection and scan from the previous covered upper bound plus one through UIDNEXT minus one. Check the bounds before constructing a range. With UIDNEXT 101 and coverage through 100, issue no request. IMAP treats 101:100 as 100:101 and 101:* can include UID 100. Reconcile older UIDs separately for flag changes and expunges. [RFC 9051 sequence ranges](https://www.rfc-editor.org/rfc/rfc9051.html#section-9)

For full recovery, fixed windows of 125 UID numbers would require 10,080 commands to reach UID 1,260,000 in the synthetic example with just 126 messages. Trial wider numeric ranges with streamed FETCH responses and bounded staging. Servers advertising PARTIAL can limit matches per UID FETCH, but the pinned typed FetchModifier only exposes ChangedSince and Vanished. [RFC 9394](https://www.rfc-editor.org/rfc/rfc9394.html) and [imap-types 2.0.0-alpha.8](https://docs.rs/imap-types/2.0.0-alpha.8/src/imap_types/command.rs.html#1875-1878)

Next mock check: interleave unsolicited flag changes and expunges during a sparse scan, interrupt on page two, and compare the restarted inventory with the server after it becomes idle. The parser probes alone establish no snapshot guarantee.

## D11 • Concurrent changes during UID fallback

2026-12-22. Standards review, high confidence in the cited wire rules. RFC 9051 permits EXPUNGE during UID FETCH and UID SEARCH. Its number identifies a message sequence position, and later positions immediately shift. FETCH responses caused by UID commands include the UID, but the number preceding FETCH is still a sequence position. A sparse UID scan alone does not establish a complete sequence-to-UID map, so applying an EXPUNGE position directly as a UID could remove the wrong message. [RFC 9051 §6.4.9](https://www.rfc-editor.org/rfc/rfc9051.html#section-6.4.9) and [§7.5.1](https://www.rfc-editor.org/rfc/rfc9051.html#section-7.5.1).

Example: the selected mailbox contains UIDs 10, 40 and 90. After fetching UID 10, the server sends `* 2 EXPUNGE`, removing UID 40, followed by `* 2 FETCH (UID 90 FLAGS (\\Seen))`. Sequence 2 now refers to UID 90. If the client had not established the whole ordered mapping, it cannot safely infer the expunged UID from the first response.

Proposed recovery rule: treat an unmappable EXPUNGE during an inventory scan as invalidating that scan's coverage. Retain the prior published view and pending intent, reconnect or reselect as needed, and repeat reconciliation with bounded retry and a visible retryable status if the mailbox continues changing. An implementation that instead maintains a complete, correctly updated sequence map needs a separate bounded-memory design. Interleaved unsolicited flag FETCH responses must also be integrated in arrival order when attributable, or trigger reconciliation. A successful tagged response is not a snapshot guarantee across multiple commands. These are design proposals, not tested adapter behavior.

Mock acceptance should exercise the example above, an interruption after the first staged page, and a reconnect after the mailbox becomes idle. Verify eventual agreement with the synthetic server, no deletion of UID 90, and preservation of pending operations. Also test repeated concurrent changes and retry exhaustion. W9 remains a separate prerequisite for publishing a completed large inventory.

## D12 • Interrupted inventory and parser measurements

2026-12-22, base 8f33418 with the [reconnect experiment](../../experiments/protocols/tests/reconnect.rs). The synthetic model stages 125 decoded UID and seen-flag pairs per page in a private map. Dropping the input after row 126 kept the published 127-row inventory intact. Three independent scans encountering an EXPUNGE after page one also left it intact. A clean retry with a late flag update matched the expected 126 rows, including UID 30 marked seen and UID 20 absent. The model abandons a connection at the first ambiguous event. It does not implement retry scheduling, persistent storage, pending actions or the byte cap. Its private map grows with the inventory.

Separate stream measurement with imap-next 0.3.4, unoptimized test profile, debug info disabled, i5-4300U. Each row generates and parses one FETCH response, UID stride 10,000, empty flags, 64-byte response limit. Each process checks the final tagged completion. The stream discards decoded rows. No mailbox map, TLS, disk or UI. Three rounds in ascending size, fresh process per size, GNU time 1.10 peak RSS in KiB. Concurrent builds affected elapsed time.

|Rows|Elapsed seconds in run order|Peak RSS in run order|
|---:|---|---|
|0|0.000155, 0.000144, 0.000164|4596, 4448, 4364|
|10,000|0.636, 0.759, 0.723|4716, 4628, 4520|
|100,000|7.768, 8.480, 14.276|4528, 4640, 4652|

Median throughput was about 11,800 rows/s at 100,000 rows. Peak RSS showed no growth trend across these sizes. This result covers the one-response-at-a-time input pattern only. Test large socket reads, backpressure and a slow storage consumer before setting budgets.

Focused run used the D9 temporary manifest with cargo test --locked --offline and cargo clippy --tests --profile test --no-deps --offline --locked -- -D warnings. Five tests passed and the measurement ran separately. To repeat, build the reconnect test with cargo test --locked --test reconnect --no-run in experiments/protocols. Set AETHER_TRIAL_ROWS to each size and run GNU time -f %M on the printed binary with --ignored --exact stream_sparse_fetches --nocapture. Full workspace feature unification can change the baseline.

Full isolated protocol workspace verification also passed in nix develop . with cargo test --manifest-path experiments/protocols/Cargo.toml --locked --offline -j 2 (five reconnect and eight existing cases, one manual measurement skipped) and cargo fmt --manifest-path experiments/protocols/Cargo.toml --all -- --check.

## D13 • SMTP recipient accounting and lock timing

2026-12-22. Source review of [Lettre 0.11.26](https://static.crates.io/crates/lettre/lettre-0.11.26.crate), SHA-256 35263186e88019728d6587ceb8f70b0ce8fd1b9eb53de5b0707fbf9aecff237e matched the [registry index](https://index.crates.io/le/tt/lettre). The docs.rs source lookup failed. High confidence in this release's source, no SMTP runtime trial.

- In src/transport/smtp/async_transport.rs lines 73–82 and 463–478, send_raw delegates to the connection and partial acceptance defaults off. In client/async_connection.rs lines 198–236, default behavior aborts on the first rejected RCPT before sending DATA. Earlier positive RCPT replies alone do not mean the message was submitted.
- With allow_partial_recipients enabled, the loop counts accepted recipients and keeps the last rejection. If any recipient succeeds it proceeds to DATA and returns the final response. A caller cannot reconstruct the rejected subset from that success. The tracing branch can emit recipient addresses and reply text. Reject this mode for Aether's recipient ledger.
- The public message_iter method at lines 392–410 writes the terminator and reads the reply in one call. A trial using explicit MAIL, RCPT and DATA commands can persist the exact accepted subset after a 354 response and **before** calling message. Require the writer's durable acknowledgement before sending content. A lock or crash after that acknowledgement and before durable final status leaves those recipients uncertain. This conservative window includes some attempts where no bytes were sent. A single high-level send would require marking uncertainty even earlier.

Proposed synthetic script: accept A, temporarily reject B (450), permanently reject C (550), then issue 354. Drop the final reply after receiving the terminator. On restart A must stay unknown, B alone can become eligible for bounded retry, and C needs correction. Repeat with a durable final 250 and with a crash between receiving 250 and committing it. Only the durable 250 case establishes server acceptance. A lock before the writer acknowledges must prevent entry into message, and a failed acknowledgement must be reconciled against durable state. Verify TLS, extension negotiation, command validation and error classification before considering a lower-level transport. [SMTP reply semantics](https://www.rfc-editor.org/rfc/rfc5321.html#section-4.2.5) and [timeout after DATA](https://www.rfc-editor.org/rfc/rfc5321.html#section-4.5.3.2.6).

## D14 • SMTP loopback trials

2026-12-22, base 40fe46e. [Synthetic scripts](../../experiments/protocols/tests/smtp.rs) use Lettre 0.11.26's async connection and explicit commands. SMTP transport and Tokio 1 features only, default features off. [Trial lockfile](../../experiments/protocols/Cargo.lock) adds Lettre (MIT), async-trait 0.1.92 and email_address 0.2.10 (both MIT OR Apache-2.0 per their package manifests). No additional native library required by this configuration. D13 explains the choice of explicit commands over partial-recipient mode.

The peer accepts A, defers B with 450 and rejects C with 550. Once those three replies arrive, B remains retryable and C permanent in every case. The server checks the envelope, the dot-stuffed body and the terminator whenever content is sent.

|Interruption or final response|Observed state for A|
|---|---|
|Disconnect before 354 or cancel while waiting for 354|Retryable|
|Disconnect or cancel after the terminator while awaiting the final reply|Unknown|
|Final 451|Retryable|
|Final 250 recorded in memory|Accepted|
|Child exits after receiving 250 before recording acceptance|Unknown in the synced file read by the parent|

Both cancellation cases drop the pending future. The peer observes EOF. After a lost final reply and separately after a 250, three further connections each issue RCPT for B alone. All three get 450 and close without DATA. Delays of 10, 20 and 40 ms and the three-attempt limit are fixture choices. The model exercises filtering across retries. Production scheduling, jitter and persistent retry limits remain open.

High confidence for those wire exchanges. Only the crash fixture syncs a file before sending content. The file contains synthetic outcomes alone. Process exit tests the gap between remote acceptance and local acknowledgement. It does not simulate power loss. The lock experiment models task cancellation, leaving integration with the actual daemon, encrypted writer and lock deadline open. No TLS, credentials, external delivery, or production adoption. A real adapter still needs capability negotiation, persistent attempt identity, durable recipient state and recovery after a failed write.

An additional disconnect during the second RCPT, after A's positive reply, left all three recipients retryable. No content had been submitted. Verification from experiments/protocols in nix develop . passed cargo test --locked --offline -j 2 (16 passed, one manual IMAP measurement ignored), cargo test --locked --offline --test smtp after adding the early disconnect (3 passed), cargo fmt --all -- --check and cargo clippy --profile test --tests --locked --offline --no-deps -j 2 -- -D warnings. Cargo audit on the experiment lockfile exited successfully with the two existing unmaintained warnings for chrono and pin-utils.

## D15 • JMAP batches and download limits

2026-12-22 • [Loopback tests](../../experiments/protocols/tests/jmap.rs) at base 6a471ec, jmap-client 0.4.5. High confidence for the pinned client and scripted responses only. The test models inbox membership in memory and uses the real core checkpoint. It does not exercise encrypted storage, queued operations or a full rebuild.

- [Request::new](https://docs.rs/crate/jmap-client/0.4.5/source/src/core/request.rs) starts with 11 capabilities. The two-capability fixture still saw Submission in the builder. Unsupported entries risk [unknownCapability](https://www.rfc-editor.org/rfc/rfc8620.html#section-3.6.1). Explicitly bind the account and restrict using to supported, required capabilities. The trial checked the outgoing Core and Mail request, 125-change limit and both [result references](https://www.rfc-editor.org/rfc/rfc8620.html#section-3.7) to created and updated IDs.
- HTTP 200 and a successful send still carried a failed final Email/get. The model rejects the entire page on that error, an unexplained notFound, mismatched accounts, missing mailbox membership, wrong oldState, unexpected object ID or duplicate call ID. Retry from the same snapshot applied the deletion, move and creation together. Continue at Email/changes newState even when Email/get reports a later state. A later get state could skip unrelated changes.
- [RFC 8620 §5.2](https://www.rfc-editor.org/rfc/rfc8620.html#section-5.2) allows overlapping lists. An updated ID also listed as destroyed returned notFound and converged to the same inbox. If missing IDs remain unexplained, bound retries and reconcile. A current cannotCalculateChanges with two dependent invalidResultReference errors cleared the cursor and retained the visible inbox. A late reset after success and a late success after reset both failed the revision check.
- [Client::download](https://docs.rs/crate/jmap-client/0.4.5/source/src/blob/download.rs) returned all 65,537 bytes with Content-Length and with chunked framing. The 64 KiB threshold is illustrative. The API has no caller-set byte ceiling and collects the body before returning a vector. [Client::send](https://docs.rs/crate/jmap-client/0.4.5/source/src/client.rs) also buffers responses before decoding. No peak memory claim. Do not rely on a post-download length check, a timeout or maxChanges for memory safety.

Keep the typed results under evaluation. Before adoption, test a transport that stops at a byte budget while streaming [binary data](https://www.rfc-editor.org/rfc/rfc8620.html#section-6.2), discards partial output and bounds JSON responses. Also test capability and account selection across multiple accounts, TLS, redirect policy, smaller server limits and persistent recovery. No live credentials or new dependencies.

## D16 • Bounded JMAP response bodies

2026-12-22 • base 0ec68b6 • [Synthetic HTTP/1.1 trial](../../experiments/protocols/tests/jmap.rs). The isolated workspace exposes reqwest 0.13.5 as a direct dev-dependency with defaults off. The lockfile adds only that edge. The same package already serves jmap-client, see [D3](#d3--cost-and-maintenance). No application dependency or feature change.

[Response::chunk](https://docs.rs/crate/reqwest/0.13.5/source/src/async_impl/response.rs) yields data frames. The trial rejects oversized declared lengths and checks each frame against the remaining allowance before writing. It awaits writes and flushes before returning the sink. It disables redirects and proxies, accepts only HTTP 200, rejects Content-Encoding and requires explicit framing on HTTP/1.

- The blob trial accepted exactly 64 KiB. For a declared 65,537 bytes the peer sent only headers. For chunked framing it sent 64 KiB and one extra byte without the terminal chunk. In both cases the client returned TooLarge and the peer observed disconnect while withholding the rest. The 64 KiB threshold is a test value.
- A short fixed-length body and missing terminal chunk failed. The reader also rejected a close-delimited response and a gzip header. Closing the staging consumer caused a write failure and disconnected the peer before the body finished.
- A Core/echo response decoded through jmap-client after clean completion at the exact byte limit. One extra whitespace byte exceeded the budget. Even a complete JSON document failed when its chunked envelope was interrupted.

High confidence for these fixtures. Prefer evaluating this reader with typed results over collecting whole responses in the D15 helpers. The blob test uses a discard sink. Real staging needs encrypted, cancellation-safe cleanup and atomic publication. JSON still allocates a bounded input buffer and a decoded object graph. Transport buffers and individual frames exist before the byte check. Peak RSS, aggregate concurrency, HTTP/2, TLS and provider behavior remain unmeasured.

## D17 • Shared accounts and small JMAP limits

2026-12-22 • base bec3709 • [Loopback tests](../../experiments/protocols/tests/jmap.rs), jmap-client 0.4.5. High confidence for these synthetic reads. The model has two fixed account bindings and no credentials beyond the existing synthetic discovery fixture.

**Account selection.** [RFC 8620 §2](https://www.rfc-editor.org/rfc/rfc8620.html#section-2) defines a primary per capability and permits omission. [Client::connect](https://docs.rs/crate/jmap-client/0.4.5/source/src/client.rs) takes the first primary map entry. Use a saved account ID and check Mail support at both session and account level. In a session with primary a and read-only shared, both requests named shared. A get reply for a with matching message IDs produced no replacement view. Replaying against shared updated only the modeled shared inbox and advanced its checkpoint to the changes page state.

**Limits.** The server allowed one call per request, two objects per get and 256 bytes per request. The trial sent sequential Email/changes and Email/get calls using Core and Mail, limiting maxChanges to the smaller of 125 and maxObjectsInGet. It checks serialized request bytes and uses D16's bounded reader. This costs an extra round trip compared with D15. A changed session state, wrong changes account or oversized page stopped before get. Missing account, absent Core or Mail, missing account Mail, zero calls, concurrency or get capacity and an insufficient byte budget prevented any API request after discovery.

**Compatibility finding.** [RFC 8621 §1.3.1](https://www.rfc-editor.org/rfc/rfc8621.html#section-1.3.1) permits null maxMailboxDepth for unlimited depth. [MailCapabilities](https://docs.rs/crate/jmap-client/0.4.5/source/src/email/mod.rs) expects an integer. The [untagged enum](https://docs.rs/crate/jmap-client/0.4.5/source/src/core/session.rs) decoded the numeric fixture as Mail and the null variant as Empty. The key survived, but typed permissions and limits disappeared. The trial uses key presence for reads. Validate the raw capability object before relying on those settings for writes.

No automatic session refresh, request subdivision for long IDs, production error classification or durable commit in this trial. A changed session needs rediscovery and account revalidation before replay. Test account removal and changed limits during refresh next.

## D18 • JMAP session rediscovery

2026-12-22 • [Loopback tests](../../experiments/protocols/tests/jmap.rs) extending D17 at c526b1e, jmap-client 0.4.5. [RFC 8620 §3.4](https://www.rfc-editor.org/rfc/rfc8620.html#section-3.4) uses sessionState to signal changes to discovery metadata. Email/changes newState tracks a different resource. Never substitute one for the other.

The pinned [Client::refresh_session](https://docs.rs/crate/jmap-client/0.4.5/source/src/client.rs) collects the response before deserialization. It replaces the session object while Client::send still reads a separately cached API URL. The trial uses the initial client's request builder with explicit account IDs and D16's bounded HTTP reader for API calls and rediscovery. The fixture pins the initial API URL and username and rejects any change to either as a conservative trial policy. Username comparison alone cannot authenticate an identity.

A change observed during Email/get invalidates the entire in-memory page. Refetch from the original discovery URL with redirects disabled, check the saved account and Mail access again, recompute the page limit and restart Email/changes at the last committed cursor. Allow one replay of these reads. There is no replay policy here for writes or submissions.

The tests check that reducing maxObjectsInGet from two to one changes the replay request. Only the replacement result reached the inbox and the checkpoint revision increased once. Negative fixtures cover a removed shared account, revoked Mail, insufficient request bytes, changed API path or username, unchanged discovery state, oversized or truncated discovery and another session change during replay.

Limited to synthetic HTTP/1.1 and an in-memory checkpoint. The initial client discovery still uses the pinned helper. Live TLS, credential binding, endpoint changes, concurrent refresh, persistent recovery and account-level failure reporting remain open.

## D19 • JMAP flag updates and partial results

2026-12-22 • [Seven synthetic trials](../../experiments/protocols/tests/jmap/set.rs) extending a2d8bf3, jmap-client 0.4.5. High confidence for the scripted messages and inspected release. One synthetic account, one revisioned flag intent per message and an in-memory queue.

**Patch encoding.** The pinned [Email::keyword](https://docs.rs/crate/jmap-client/0.4.5/source/src/email/set.rs) builder serialized removal as false. [RFC 8621 §4.10](https://www.rfc-editor.org/rfc/rfc8621.html#section-4.10) uses null to remove $seen. Use a narrow keywords/$seen patch with true or null to preserve unrelated keywords. The loopback server checked the patch and ifInState. It did not evaluate a provider's response to false.

**Receipts.** [RFC 8620 §5.3](https://www.rfc-editor.org/rfc/rfc8620.html#section-5.3) defines per-ID outcomes. A null value under updated confirmed A while forbidden under notUpdated left B blocked. The write path kept that evidence even when sessionState changed. Refresh metadata before further work. Never replay a write through D18. The [SetResponse helper](https://docs.rs/crate/jmap-client/0.4.5/source/src/core/set.rs) checks successes first, so the model checks for overlapping or foreign IDs before consuming results. Wrong accounts or contradictory old states leave uncertainty intact. An omitted ID remains unknown, and late receipts cannot remove a newer revision.

**Conflicts.** stateMismatch aborted the conditional write. A fresh Email/get confirmed A independently and left B blocked with its desired value. The [keywords accessor](https://docs.rs/crate/jmap-client/0.4.5/source/src/email/get.rs) returns an empty list on omission. The probe verifies the property is present before interpreting absence of $seen. A missing field aborts the entire reconciliation, while an explicit empty object confirms unread. No write receipt or targeted read advances a sync checkpoint.

**Failure boundary.** Read-only access and low object or request limits left the queue ready without sending. The model marks intent unknown before I/O. A truncated reply kept both intents unknown and prevented another dispatch. The tests do not establish durable crash recovery, cancellation behavior, duplicate JSON member detection, conflict UI or real mailbox permissions. All per-item errors are held for review in this model. Next evaluate how to reconcile an unknown flag update after a lost reply while preserving later user edits. Submission recovery is separate.

## D20 • Flag readback after a lost reply

2026-12-22 • [Synthetic JMAP trials](../../experiments/protocols/tests/jmap/set.rs) extending 32e1031, jmap-client 0.4.5. One account, one outstanding flag intent and at most one queued edit per message. High confidence for the scripted interleavings only.

[Email/get](https://www.rfc-editor.org/rfc/rfc8621.html#section-4.2) can show that a read/unread goal is satisfied. It cannot identify which action caused the observed flag. The [get state](https://www.rfc-editor.org/rfc/rfc8620.html#section-5.1) covers all objects of that type in the account. Keep the sync checkpoint independent of these targeted reads.

After a truncated Email/set response, the trial queued opposite edits for A and B. Three reads followed without resending the write.

1. Both messages were seen. A's original mark-read goal was met. B's original mark-unread remained uncertain even though the observed flag matched the newer edit. Releasing that edit now could lose it if the original write finished later.
2. Both were unread. This satisfied A's newer edit and B's original one. B's newer edit became eligible for its own read.
3. Only B was requested. Its desired seen flag was still absent, so the newer edit stayed blocked.

The model compares the current intent with the exact snapshot requested, including revision. Repeating a delayed result after two toggles cannot clear the later revision even when its desired value is identical. Wrong accounts, repeated or unexpected IDs, invalid keywords and notFound abort the entire staged read. The initial draft injected a late receipt after truncation. The verified script obtains evidence solely through subsequent reads.

Limits include in-memory state, a fixed number of reads and no crash or simultaneous provider test. An unmet unknown head can remain unresolved indefinitely. A future adapter needs a bounded reconciliation schedule and user-visible resolution. This evidence applies to flag goals only. It cannot establish submission acceptance or justify automatic write replay.

## D21 • Bounded flag reconciliation

2026-12-22 • [Four loopback trials](../../experiments/protocols/tests/jmap/set/checks.rs) extending baf9e97 with jmap-client 0.4.5. High confidence for these scripted exchanges in one synthetic account. The read budget and delay limits are experimental.

[HTTP 429](https://www.rfc-editor.org/rfc/rfc6585.html#section-4) can include a retry delay. [Retry-After](https://www.rfc-editor.org/rfc/rfc9110.html#section-10.2.3) allows an HTTP date or a number of seconds after receiving the response. On 429 or 503 the trial uses a single decimal value as a minimum wait. It pauses on duplicate, malformed or overflowing values and on dates, pending a date parser and clock policy. A wait over 60 seconds stops automatic checks to avoid retrying early. Missing or zero delays leave the local backoff in effect.

[JMAP method errors](https://www.rfc-editor.org/rfc/rfc8620.html#section-3.6.2) distinguish serverUnavailable from other failures. The model retries reads after serverUnavailable, a transport interruption or an unmet goal, with at most three reads total. It uses equal jitter in the ranges 0.5–1 and 1–2 seconds, extended by any server minimum. The trials inject the clock and jitter inputs.

- A 429 received at second 2 with a seven-second delay prevented another request until second 9. That read confirmed A. At second 11 only B was requested and confirmed.
- After serverUnavailable, a 503 and a read that confirmed neither goal, the model reported “Read status still uncertain. Review pending changes.” Advancing the clock did not restart checks. Both intents stayed unknown and ineligible for dispatch.
- A 403 or an unsupported delay stopped checks without discarding either edit. A throttled Email/set left both edits unknown. After the delay the only request was Email/get. Cancelling it before the response completed left checks stopped and both edits pending.

The status text is a test result only. No production UI, real provider, session refresh or account-wide rate coordination was tested. State lives in memory, so a restart could reset the budget or shorten a wait. Evaluate that boundary before relying on these limits across sessions. No result here authorizes automatic replay of a write or submission.

## D22 • Reconciliation state across restart and lock

2026-12-22 • [Two loopback trials and a record check](../../experiments/protocols/tests/jmap/set/checks.rs) extending 288e872 with jmap-client 0.4.5. High confidence for these scripted exchanges in one synthetic account. An in-memory string stands in for the store.

**What survives.** One record holds the queue (revision, desired flag and status per ID), the number of reads spent and the remaining wait in milliseconds, rounded up. It is replaced in full before each read is sent and again after the outcome, so a queue change and its budget change land together. After a 429 with Retry-After 7 received at second 2 the record was `{"checks":[1,7000],"pending":{"A":[1,true,"Unknown"],"B":[1,false,"Unknown"]}}`.

**What is recomputed.** The deadline is the loading process's clock plus the saved wait. Retry-After seconds count from receipt of the response ([RFC 9110 §10.2.3](https://www.rfc-editor.org/rfc/rfc9110.html#section-10.2.3)). A monotonic [Instant](https://doc.rust-lang.org/std/time/struct.Instant.html) means nothing to another process, and a [SystemTime](https://doc.rust-lang.org/std/time/struct.SystemTime.html) deadline would fire early after a forward clock step. Restarting the saved wait never sends early. It can wait longer than the server asked, by at most the saved wait of 60 seconds or less. Fresh discovery supplies session limits. The requested IDs come from Unknown intents, and the 60-second cap applies again. A finished episode stores only "done". Loading it yields review if anything is still pending, otherwise confirmed.

- **Restart while throttled.** With the new process clock starting at zero the loaded state was due at 7 s with one read spent. Nothing was sent at 6.999 s. The read at 7 s confirmed neither goal. A lock during the following wait and an unlock at 9 s, after the old due time of 8 s, gave a new due time of 10 s. Nothing was sent at 9.999 s, and the third read ended the budget. After a further restart with the clock at its maximum the status was “Read status still uncertain. Review pending changes.” No connection was made, both intents stayed Unknown and Email/set was refused.
- **Lock during each read.** The server received each request before the poll was dropped. Each unlock reloaded waits of 0, 0.5 and 1 s, then review. Exactly three requests reached the server.
- **Damaged records** were refused whole: truncated JSON, four reads spent, a missing wait, an unknown stage, an unknown intent status and an unknown ID. A saved wait of 61 s paused checks instead of retrying. Stops keep their user-visible message across a reload but not the detailed reason.

**Changed from D21.** D21 stopped checks when a read was cancelled, because the budget was charged only after the reply. D22 charges it durably before sending, so a cancelled read counts as an inconclusive one and checks resume with the remaining budget. A lock therefore no longer ends in “Checks stopped. Check account access”, which named the wrong cause. The D21 cancellation test now expects due at 3.5 s with one read spent.

Mutation checks, each restored afterwards. Ignoring the saved wait on reload failed four of the seven `set::checks::` tests, including the restart (due at 0 instead of 7 s) and the lock trial (waits 0, 0, 0). Removing the save before the read let four requests through the lock trial and left the D21 test without a record. The restart trial still passed because it cancels nothing. Resetting spent reads on reload also let four requests through the lock trial and failed the restart and record checks.

Limits. No file, fsync or process exit. A crash between receiving a reply and committing it is not modelled. That window can lose a server delay and allow one read earlier than requested, like the D14 gap after a final 250. The model trusts a well-formed record. A tampered record that turns Unknown into Ready would replay, so integrity must come from the encrypted store, which is untested here. Lock drops the future and in-memory state but closes no store and measures no latency. Lock writes nothing, so the saved wait restarts in full after unlock. The write path's claim is still not saved with the episode record. One account. No account-wide throttle shared with sync or writes, and no user action that starts a new episode after review. No result here authorizes automatic replay of a write or submission.

Next candidate: commit the Email/set claim and the first episode record before the write leaves the process. Without it, a lock or crash during the write reloads Ready intents and could send the same uncertain write again.

## D23 • Saving the flag-write claim

2026-12-22 • [Two loopback trials](../../experiments/protocols/tests/jmap/set/checks.rs) extending 6893b26 with jmap-client 0.4.5. High confidence for these scripted exchanges in one synthetic account, using D22's in-memory record.

D19 marks the sent intents Unknown before any I/O, but only in memory. A hook after that claim now replaces the record with the Unknown queue and a first episode due at once with no reads spent, before the request leaves the process. After the outcome the record carries the write's Retry-After as the first wait, or no wait. A refusal before any I/O, before or after the claim, restores the previous record.

- **Lock during the write.** The server received Email/set and the write was dropped. Unlock loaded both intents Unknown with the first read due immediately. Another write attempt was refused without a connection. The single Email/get that followed confirmed both goals, and the record then loaded as confirmed with an empty queue.
- **Throttled write.** A 429 with Retry-After 3 saved `[0,3000]` with both intents Unknown. Loading it gave a first read due at 3 s. A second write attempt was refused and left the record byte for byte.
- **Oversized request.** With maxSizeRequest 1 the claim happened, the request was refused before sending and both intents returned to Ready. The record stayed empty, so no review status appeared for a write that never left.

The first draft saved a new record after any claimed write, including the oversized case. A reload would then have shown “Read status still uncertain” for Ready intents. The third case guards that.

Mutation checks, each restored afterwards. Without the save in the hook, unlock after a lock mid-write loaded both intents Ready, which would let the same Email/set go out again. Without restoring the previous record on refusal, the oversized write left an episode record holding Ready intents. The first draft's version of that fault also reset a saved 3 s delay to zero after a refused write.

Limits. Same in-memory record as D22, with no fsync or process exit. A crash between receiving the write's 429 and saving it reloads the first read with no wait, so at most one read goes out earlier than the server asked. The hook rewrites the whole queue on every claim. One queue per record and one account. A real store would scope the record by account and protocol epoch. No result here authorizes automatic replay of a write or submission, and submission recovery stays separate ([D14](#d14--smtp-loopback-trials)).

Next candidate: session limits that shrink across a restart. By reading the code (untested), a rediscovered maxObjectsInGet below the number of Unknown intents makes the read refuse before I/O, and checks stop with “Check account access”, which names the wrong cause. Decide whether reads split within the budget or the stop gets its own message.

## D24 • Chunked flag readback rounds

2026-12-22 • [Four loopback trials](../../experiments/protocols/tests/jmap/set/checks.rs) extending 2606da9 with jmap-client 0.4.5. The user chose chunking over a separate stop message. High confidence for these scripted exchanges in one synthetic account with two intents, using D22's in-memory record.

[RFC 8620 §2](https://www.rfc-editor.org/rfc/rfc8620.html#section-2) makes maxObjectsInGet the most IDs a client may request in one /get call, and [§5.1](https://www.rfc-editor.org/rfc/rfc8620.html#section-5.1) lets a server answer more with requestTooLarge. D23's next candidate, a rediscovered limit below the number of Unknown intents, therefore needs smaller requests rather than a stop.

**Rules.** A check round covers every Unknown intent in chunks of at most maxObjectsInGet IDs, capped at 125, one Email/get per chunk. A round spends one read from the budget of three, however many requests it takes. Before each request the record marks that chunk's IDs as read in the round, so a chunk that is throttled, cancelled or cut off counts as inconclusive for its round and waits for the next one. Once a round's first chunk is sent the round counts as spent. No throttle, lock or restart can undo that, and its remaining chunks complete it. An answered chunk settles its IDs at once and lets the next chunk go immediately. Any other outcome waits for the larger of Retry-After and the local backoff before the next chunk. Only Email/get is sent, so no Email/set is ever repeated.

A missing or zero maxObjectsInGet stops checks before any request with “Checks stopped. The server reported no usable read limit. Review pending changes.” A zero limit would forbid every get. A missing field makes the pinned [untagged capability enum](https://docs.rs/crate/jmap-client/0.4.5/source/src/core/session.rs) decode Core as another variant, so core_capabilities returns nothing. The record saves this stop as "limit".

While a round is partway through, the record adds the IDs already requested, for example `{"checks":[0,0,["A"]],...}`. A round that fits one request keeps D22's format, and all D21–D23 tests passed unchanged.

Results with maxObjectsInGet 1 and intents A and B:

- **Budget.** Round 1 asked for A, then B. A stayed unmet and B settled with its own chunk. Rounds 2 and 3 asked for A alone at 0.5 s and 1.5 s, then review. Four requests made three rounds, the same budget as under a larger limit.
- **Throttle partway.** A was confirmed, then the chunk for B got 429 with Retry-After 4. The record held only B, round 1 spent and a 4 s wait. After a restart nothing was sent at 3.999 s, and B was confirmed at 4 s.
- **Lock partway.** A lock during the chunk for A left round 1 with A marked as read and a 0.5 s local wait. After unlock nothing was sent at 0.499 s. The next request asked for B only, and A came back in round 2 at 1 s.
- **Missing or zero limit.** Both stopped without a connection, with the new message, which survived a reload. Both intents stayed Unknown.
- **Damaged records** were also refused for an unknown ID in the round, a round field that is not a list, and an extra field.

Mutation checks, each restored afterwards. Spending a read per request failed three tests, for example round 1 ending with two reads spent. Not saving round progress made unlock reload a plain due state that would ask for A again, failing two tests. Ignoring Retry-After on a throttled chunk cut B's wait to 0.5 s and failed four tests, three of them from D21–D22. Discarding per-chunk settlement failed five tests. Accepting a zero limit stopped checks with the access message instead.

Limits. Only two IDs and a limit of 1. No round with more than two chunks or uneven chunk sizes. Chunks go out one at a time in ID order and ignore maxConcurrentRequests. maxSizeRequest is still checked per request, but chunk sizes do not adapt to it. A chunk throttled in every round never gets an answer, and the episode ends in review. A round's progress keeps IDs confirmed earlier in that round, which is harmless but untidy. Same in-memory record as D22, with no fsync or process exit, and one account.

Next candidate: throttle state shared across the account. A 429 on sync reads or a flag write currently delays only its own episode, so other request paths can keep calling a server that asked for a pause.

## D25 • One pause for the whole login

2026-12-22 • [Five loopback trials](../../experiments/protocols/tests/jmap/set/throttle.rs) extending 42b0729 with jmap-client 0.4.5. High confidence for these scripted exchanges with one synthetic login, using an in-memory stand-in for the store.

**Whom a pause covers.** [RFC 6585 §4](https://www.rfc-editor.org/rfc/rfc6585.html#section-4) leaves open how a server identifies the user and counts requests. It names authentication credentials and the entire server as examples. The trial therefore scopes a pause to the login: every JMAP account reached with the same credentials, shared accounts included. That can hold back an account the server would still have served. The narrower choice, one pause per account, could keep calling a server that asked for quiet. Each login has its own clock, so another login is unaffected by construction. No trial runs two.

**Rules.** Email/changes, Email/get, Email/set and session rediscovery now leave through one function. It refuses while the login is paused, and a 429 or 503 on any of them starts the pause. Retry-After counts from receipt of the response ([RFC 9110 §10.2.3](https://www.rfc-editor.org/rfc/rfc9110.html#section-10.2.3)). A refusal means nothing was sent.

- A refused write returns its intents to Ready and restores the previous record, like D23's oversized request.
- A due flag check waits without spending a read.
- Replies can overlap, so a pause only grows. A later success or shorter delay does not end it.
- The remaining wait is saved with the login, not with an episode. A restart waits it again in full, as in D22. The next request after the pause clears it.
- D21 stops flag checks when a delay exceeds 60 seconds. The login has no such cap, because stopping all sync over a readable delay would be worse than waiting for it. A delay the client cannot read, including an HTTP date, has no known end and keeps the login paused.

Results:

- **Throttled sync.** A 429 with Retry-After 5 on Email/changes for the shared account held back Email/set, a due flag check and rediscovery at 4.999 s, the first two for the user's own account. No connection was made, both edits stayed Ready, the write's record was unchanged and no read was spent. Email/set and the check went out at 5 s.
- **Throttled write.** A 429 with Retry-After 3 at second 1 held back sync at 3.999 s. After a restart with the clock at zero nothing was sent at 2.999 s. At 3 s the page was applied from the original cursor and the saved wait was cleared.
- **Throttled rediscovery.** A 503 with Retry-After 4 on the session fetch kept the old session and held back a write at 3.999 s. Before D25 this reply was reported as an unexpected response.
- **Overlap.** With two requests in flight, replies of 7 s then 2 s, 2 s then 7 s, and 7 s then 200 all left a 7 s pause.
- **Other delays.** 3600 s ended exactly on time, also after a restart. An HTTP date and an overflowing number still refused requests a year later, before and after a restart. A 429 without Retry-After started no login pause.

Mutation checks, in scratch copies. Nine faults each failed at least one trial: the gate ignored, a shorter delay replacing a longer one, a check ignoring the pause, a refused write left Unknown, a refused write overwriting the record, an unreadable delay not pausing, the pause not saved, rediscovery bypassing the gate, and an ended pause not cleared. The first draft had the last fault. It would have repeated an old pause in full at every unlock.

Limits. An unreadable delay stops the login with no way to resume, so D25 is not usable as it stands against a server that sends dates. No login status is shown: a waiting flag check still says “Checking read status”. A 429 without Retry-After slows only the path that received it. jmap-client's own first connection, blob downloads and uploads, and push do not pass the gate. All paths may resume at the same moment, because the pause adds no jitter. If nothing is sent between the end of a pause and a restart, the saved wait runs again. Repeated locks during a long pause extend it each time. A crash between receiving a 429 and saving it loses the pause. One task and no threads, so no request can start between the check and the send. No result here authorizes automatic replay of a write or submission.

Next candidate: Retry-After dates. They are valid HTTP and now stop a whole login. The trial needs a parser (none is in the lockfile) and a rule for a wrong local clock, for example measuring the delay from the response's own Date header.

## D26 • Retry-After dates

2026-12-22 • [Table trial](../../experiments/protocols/tests/jmap/set/throttle.rs) extending 3fec8f8 with jmap-client 0.4.5 and httpdate 1.0.4. High confidence for the scripted headers.

**Rule.** A Retry-After date becomes a delay by subtracting the same response's [Date](https://www.rfc-editor.org/rfc/rfc9110.html#section-6.6.1) header, counted from receipt. Both values come from the server, so a wrong local clock does not matter. Date is stamped at or before receipt, so the wait can run over by the transit time and the lost fraction of a second, but not under if the server's Date is honest. A date at or before Date asks for no wait. A missing, repeated or invalid Date leaves the delay unreadable, and D25 then keeps the login paused. Servers with a clock must send Date on a 429 but [may omit it on a 503](https://www.rfc-editor.org/rfc/rfc9110.html#section-6.6.1). Falling back to the local clock was rejected: a fast clock would send early and a clock reset to 1970 would wait for decades.

**Results.** Twelve header pairs through Email/changes, none near the real time. All three [HTTP-date formats](https://www.rfc-editor.org/rfc/rfc9110.html#section-5.6.7) gave 5 s. A date one day later gave 86400 s, a server clock in 2099 gave 9 s, and present or past dates gave 0. A missing, invalid or repeated Date and a date with a numeric zone were unreadable. D21's 60-second cap for flag checks still applies to the computed delay.

**Dependency.** The user approved [httpdate](https://github.com/pyfisch/httpdate) for this workspace on 2026-12-22. MIT OR Apache-2.0, no runtime dependencies, `forbid(unsafe_code)`. 1.0.4 is from 2026-12-14. Its only library change since 1.0.3 (2023) rejects an RFC 850 date without a space before the time, read in a diff of both crates. The lockfile gained that one package, and its checksum matches the reviewed file. Use in the daemon needs its own approval.

Mutation checks, in a scratch copy. Measuring from the local clock, using it when Date is missing, accepting the first of repeated headers and calling a passed date unreadable each failed the trial.

Limits. An unreadable delay still pauses the login with no way to resume, and no status says so. A readable but absurd date can pause it for years. httpdate rejects a leap second (:60), which HTTP allows. A proxy that rewrites Date but not Retry-After would skew the wait.

Next candidate: how a login leaves a pause that is unreadable or far too long. This is a product choice (a manual resume, a capped automatic retry, or both) and needs the user's decision.

## D27 • One page contract over the real store

2026-12-22 • Model trial (experiments/protocols/tests/contract.rs at 9647fee, since moved to the daemon's [mailbox tests](../../crates/daemon/src/mailbox/tests.rs)) extending 804ae57, supporting the proposed [adapter contract](../design/provider-interface.md). High confidence that the page rules converge on these models. The servers are in-memory models, so this adds no wire evidence.

**Setup.** One driver commits pages from two adapters into the encrypted store. The JMAP model pages changes and queries. The IMAP model has UID windows, epochs and an undivided QRESYNC report. Pages hold 3 changes. Each of 40 seeds ran both models for 60 random steps: edits, edits between two requests of one page, lost history or a new UIDVALIDITY, reconnects, and pages that arrived but were never committed. That gave 165 resets, 510 lost pages and 209 split deltas. When the server went quiet, IDs, flags and contents all matched it.

**Findings.**

- **D15's notFound rule can loop forever.** [RFC 8620 §5.2](https://www.rfc-editor.org/rfc/rfc8620.html#section-5.2) lets a server divide changes over pages, so an ID can be created in one and destroyed in a later one. Email/get then says notFound on every replay. With the rule in place, seed 3 made no progress even against a quiet server. The contract treats notFound for a requested ID in the checked account as a deletion.
- **Paging a JMAP scan by position lost messages.** Continuing after an anchor ID did not. A vanished anchor restarts the scan.
- **An IMAP report longer than a page keeps the old cursor until its last page.** Storing the new cursor early lost changes, as D9 predicted.
- **The daemon must reconnect after `Expired` too.** The first draft did not, and the IMAP model then committed the rest of an old epoch's report under the new epoch. It healed at the next poll, but the wrong rows were visible until then.
- **"No more changes" is as old as the report.** A message that arrived while a split report was being read appears at the next poll. The first version of the test took this for a loss.
- **The store cannot release a claimed intent.** A write refused before it left stays uncertain, and queueing it again changes nothing. D25 needs this, so schema v5 should add it.

Mutation checks, in scratch copies. Each failed the trial: the new IMAP cursor on the first partial page, no reconnect after a lost page, no reconnect after `Expired` (caught only after an epoch check was added), scan cursors taken at the end for each protocol, notFound rejecting the page, paging by position, and no page cap.

**Dependencies.** The isolated workspace gained aether-storage by path, plus tempfile. All 11 new lock entries have the versions the main workspace already uses.

**Update, schema v5 ([T26](../logs/index.md)).** The trial now keeps the read flag in marks instead of the text, and deltas send marks alone for messages that existed at the cursor. No page was refused for marking an unknown message, so both cursors kept rule 2. The store can now release a claimed intent, and the test of that gap became a test of the release.

Limits. No async, cancellation, network or timing. Writes, content download and scope discovery are written in the contract but not exercised here. The JMAP model returns changes oldest first, although servers may start with the newest. IMAP servers without QRESYNC, and `EXPUNGE` during a scan (D11), are not modelled. Bodies are one short line, and the 1 MiB cap is checked but not tested.

## D28 • JMAP in the daemon tests

2026-12-22 • [Adapter](../../crates/daemon/src/mailbox/jmap.rs) and [HTTP scripts](../../crates/daemon/src/mailbox/tests/wire.rs) on b2d0489. The user directed the dependency review and JMAP adapter work. Scope is the loopback step of [ADR-0009](../decisions/ADR-0009-adapter-contract.md). All three dependencies are for tests only. Live transport, credentials and production library adoption remain open.

### Dependency review

Checked the unpacked crates, local crates.io index, both lockfiles and RustSec. Dates below are the pinned releases' publication dates. All four direct candidates declare MIT OR Apache-2.0 and the index showed none yanked.

|Candidate|Decision for this step|
|---|---|
|[jmap-client 0.4.5](https://github.com/stalwartlabs/jmap-client), Nov 29|Keep in the isolated trials. Typed replies are useful but its `src/client.rs` collects discovery and API bodies before parsing, too late for the D16 limit. D17 and D19 also found nullable capability loss and a false keyword removal value. Depends on [unmaintained chrono](https://rustsec.org/advisories/RUSTSEC-2026-0543.html) and enables TLS and HTTP/2 on reqwest.|
|[reqwest 0.13.5](https://github.com/seanmonstar/reqwest), Sep 8|Use the underlying async client directly, defaults off. [Read chunks](https://docs.rs/reqwest/latest/reqwest/struct.Response.html#method.chunk) before appending and [disable retries](https://docs.rs/reqwest/latest/reqwest/retry/fn.never.html). No proxy, redirects or TLS on this loopback-only port. Avoids writing an HTTP parser.|
|[serde_json 1.0.157](https://github.com/serde-rs/json), Dec 7|Decode the bounded input and check the fields used by each method. Includes fixes for [0649](https://rustsec.org/advisories/RUSTSEC-2026-0649.html), [0650](https://rustsec.org/advisories/RUSTSEC-2026-0650.html) and [0659](https://rustsec.org/advisories/RUSTSEC-2026-0659.html). Dynamic values require manual validation and collapse repeated object keys. Revisit strict decoding before live use.|
|[httpdate 1.0.4](https://docs.rs/httpdate/1.0.4/httpdate/), Dec 14|Retain D26's parser and server-clock rule. No runtime dependencies. Its previous release was in 2023.|

The root lockfile adds 32 packages. Each version and checksum already appeared in experiments/protocols. All added manifests declare MIT, Apache-2.0 or a choice of both. The only new `links` key is in wasm-bindgen-shared for a different target. No added Linux native library. The direct versions compiled on the pinned toolchain. Recheck the advisories, licenses, feature graph and native TLS costs before promotion to runtime dependencies.

### Evidence and gaps

The [driver](../../crates/daemon/src/mailbox.rs) now runs the wire adapter against the real encrypted store in tests. A partial scan stays hidden after interruption. A wrong-account hydration reply preserves the old cursor and the message that a pending deletion would remove. The retry advances through an intermediate cursor. A lost flag-write reply triggers rediscovery and readback before a later edit. The scripts also check [overlapping change lists](https://www.rfc-editor.org/rfc/rfc8620.html#section-5.2), [anchor paging](https://www.rfc-editor.org/rfc/rfc8620.html#section-5.5), [keyword syntax](https://www.rfc-editor.org/rfc/rfc8621.html#section-4), changed sessions, account removal, ambiguous receipts, pauses and a valid chunked response at 1 MiB and one byte over it.

High confidence for these HTTP/1.1 scripts only. A byte limit on JSON input does not measure peak memory or bound total cached mail. No live authentication, TLS, provider interoperability, shared accounts, full bodies, attachments or JMAP submission in this step.

## D29 • JMAP submission

2026-12-22 • [Transport](../../crates/daemon/src/mailbox/jmap/submission.rs) and [loopback cases](../../crates/daemon/src/mailbox/tests/wire/submission.rs) at base 4ce5ddd. F step 4 under [ADR-0007](../decisions/ADR-0007-outgoing-mail.md) and [ADR-0009](../decisions/ADR-0009-adapter-contract.md). Uses D28's test dependencies unchanged.

- [RFC 8620 §6.1](https://www.rfc-editor.org/rfc/rfc8620.html#section-6.1) gives uploaded bytes an immutable blob ID. The server may issue another ID for identical bytes. [RFC 8621 §4.8](https://www.rfc-editor.org/rfc/rfc8621.html#section-4.8) permits duplicate rejection by Message-ID alone and repair of invalid MIME. A search hit or an alreadyExists error alone cannot identify the exact frozen message. Check the blob before using a draft and defer if uncertain.
- [RFC 8621 §7.5](https://www.rfc-editor.org/rfc/rfc8621.html#section-7.5) makes submission creation the delivery decision. Filing adds a second method response with the same call ID. The script returns a successful send and a failed move. The ledger retains acceptance. Explicit rcptTo keeps Bcc out of the uploaded bytes and allows the envelope to exclude a canceled To recipient.
- [RFC 8621 §7](https://www.rfc-editor.org/rfc/rfc8621.html#section-7) allows submission records to disappear immediately. [Query](https://www.rfc-editor.org/rfc/rfc8621.html#section-7.3) by Email and identity narrows the result. A subsequent [get](https://www.rfc-editor.org/rfc/rfc8621.html#section-7.1) verifies the account, record, Email, identity, exact envelope and final undo status. Absence, a different recipient, account or Email, and cancellation all stayed unknown after a dropped reply. A single matching result settled the claim as accepted. No case submitted twice.

The daemon serializes the two paths for a shared login. A scripted 503 during submission paused the account across lock and unlock. The first message stayed unknown and the next kept zero attempts. A JMAP rate limit uses the same backoff path. Only a specific rejection of the creation allows a retry. This avoids racing separate workers at the cost of delaying a send behind a long sync round.

High confidence for scripted HTTP/1.1 only. No external provider or concurrent external draft editor was exercised. A normalized envelope can leave a successful send unknown. The one evidence check runs inside the original attempt. A lock or crash can end it before positive evidence arrives. See the [implementation limits](../design/submission.md#step-4--loopback-jmap-submission).

## D30 • IMAP in the daemon tests

2026-12-22 • [Adapter](../../crates/daemon/src/mailbox/imap.rs) and [loopback cases](../../crates/daemon/src/mailbox/tests/imap.rs) at base 4946653, with imap-next 0.3.4, imap-codec 2.0.0-alpha.10 and imap-types 2.0.0-alpha.8. Builds on D7 and D9 to D12.

- **Library use.** Only the state machine is used, without its default `stream` feature, so the adapter reads the socket in 4 KiB pieces and TLS stays our choice. A response is capped at 1 MiB instead of the default 100 MiB. The library writes a range of one UID as `5`, not `5:5`.
- **D9's cases pass.** A modseq announced before the connection ends is not used. A new UID outside the report is found through UIDNEXT. Another epoch expires the cursor and refuses to send an old intent. NOMODSEQ expires a QRESYNC cursor.
- **Random faults.** 20 accounts per mode sync over real sockets, while a synthetic server changes messages during answers, cuts connections and changes epochs. With QRESYNC: 76 expired positions, 61 lost connections and 90 long reports. Without: 205 lost connections, with expired positions not counted. Every store matched its server at the end.
- **Do the tests notice?** Three deliberate faults each failed a test: moving the cursor before a report ends, dating a scan from its end, and ignoring the digest. The first was caught only by the scripted case, not by the random one.

Cost: 15 more packages in the lockfile, none in the installed daemon. cargo audit warns that chrono 0.4.46 is unmaintained ([RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543)). It comes with imap-types. imap-next's last release was 2026-02-18 and its last repository push 2026-04-24, so check its maintenance again before production use.

High confidence for the scripted wire cases. No real server was used. Speed, memory and large folders were not measured.

## D31 • Login and discovery on public servers

2026-12-22 • For the [connection proposal](../design/connections.md). Read from public servers before any login, with certificate checks on. No real name or credential was sent. One request per server from one place, so another region or account may differ. High confidence for what was read, none for what follows a login.

**IMAP on port 993.** All eight answered with TLS 1.3 and an OK greeting.

|Server|Password login|SASL-IR|QRESYNC or CONDSTORE listed|
|---|---|---|---|
|imap.mail.me.com (iCloud)|PLAIN|yes|neither|
|imap.fastmail.com|PLAIN, LOGIN|yes|both|
|imap.gmail.com|PLAIN|yes|neither|
|imap.mail.yahoo.com|PLAIN|yes|neither, but its own XYMHIGHESTMODSEQ, UIDONLY and PARTIAL|
|imap.gmx.com|PLAIN, LOGIN|yes|neither|
|imap.mailbox.org, posteo.de (Dovecot)|PLAIN, LOGIN|yes|neither. The reply says that more is listed after login|
|outlook.office365.com|none, LOGINDISABLED, XOAUTH2 only|yes|neither|

**JMAP.** `api.fastmail.com/.well-known/jmap` answers 302 to `/jmap/session` on the same host. That address answers 401 with `WWW-Authenticate: Bearer` without credentials, with an invalid token and with Basic. `fastmail.com/.well-known/jmap` leads to a 404 on www.fastmail.com, so the mail domain alone does not find the server. Its SRV record names api.fastmail.com. A [report from a live account](https://github.com/huacnlee/omamail/issues/37) has `apiUrl` on phl.api.fastmail.com.

**Login through imap-next 0.3.4.** A scratch program without a network drove AUTHENTICATE PLAIN. With an initial response it is one line, without one the library asks for the data after the server's `+`. OK, NO with a known code and NO with an unknown code all arrive as the same typed event with the code. The event also carries the command, password included. If a server answers an initial response with another `+`, the library asks for data again, and the adapter must not answer with the password a second time. `write_fragment` sends each written line to `tracing` at trace level, secrets included.

**From documents, not tested.** RFC 8314 (TLS from the first byte), RFC 9051 §6.1.1 (PLAIN is mandatory for servers), RFC 3501 §6.2.3 (LOGIN as a last resort), RFC 5530 §3 (login codes), RFC 8620 §2.2 (discovery follows redirects, with no rule found about credentials). [iCloud](https://support.apple.com/en-us/102525): IMAP user name is the part before the @, SMTP takes the full address on port 587. [Microsoft](https://learn.microsoft.com/en-us/exchange/clients-and-mobile-in-exchange-online/deprecation-of-basic-authentication-exchange-online): no password login for IMAP. James and Stalwart accept Basic and Bearer for JMAP, and Cyrus documents Basic. Cyrus sends a relative `apiUrl` unless `jmap_base_url` is set.

## D32 • The IMAP adapter against Dovecot

2026-12-22 • First run of the [adapter](../../crates/daemon/src/mailbox/imap.rs) against a server that is not ours: Dovecot 2.4.5 from nixpkgs, as a normal user on loopback with TLS, the test certificate, maildir and one synthetic user. High confidence for Dovecot in this setup, none for other servers. The trial was a temporary test in a copy of the tree and is not kept.

It ran once with QRESYNC and once without (`imap_capability { QRESYNC = no, CONDSTORE = no }`). A second client, Python's imaplib, changed the mailbox in between. No change to the adapter was needed.

- **Login** with SASL-IR worked. A wrong password was `LoginRefused`, after the 2 seconds that Dovecot waits.
- **Reading:** two folders, one with a modified UTF-7 name, and nine messages in pages of three. An encoded subject, one with quotes and a backslash, and one of 6,000 characters were read. Where the long one was cut was not checked.
- **Writing** a system flag, clearing one and adding a keyword were each `Done` and read back. A write to a UID that does not exist was answered with OK alone, so it was `Unknown`, and the check then found no message.
- **With QRESYNC,** the changes of both clients, a deletion and a new message arrived in three deltas. **Without it,** the same changes expired the cursor, as designed.
- **A folder deleted and created again** under the same name expired its cursor.

Dovecot adds the keyword `$HasNoAttachment` by itself, which is stored like any other flag.

Not covered: large folders, a long report, a lost connection, SASL without an initial response, and any hosted provider.

## D33 • The JMAP adapter against Stalwart

2026-12-22 • First run of the [adapter](../../crates/daemon/src/mailbox/jmap.rs) and its [submission](../../crates/daemon/src/mailbox/jmap/submission.rs) against a server that is not ours: Stalwart 0.15.5 from the pinned nixpkgs, as a normal user, with TLS, the test certificate and one synthetic user. Server and test ran in a network namespace with nothing but loopback. High confidence for Stalwart in this setup, none for other servers. The trial was a temporary test in a copy of the tree and is not kept. It used the real sync task, store and outbox. A second client in Python changed the mailbox in between and read the results.

- **Discovery and login:** the server redirects to `/jmap/session` and gives absolute addresses. A wrong password was `LoginRefused`. Only Basic was tried, not a token.
- **Reading:** seven messages in pages of three, and one delta with a flag, a deletion and a new message. What was stored matched the server each time.
- **Writing:** setting and clearing a system flag and adding the keyword `work/x~y` arrived. A change to a message that does not exist was refused as gone.
- **Sending did not work at first.** The draft gets another blob ID than the upload it was made from, with the same size. RFC 8620 §6.1 allows that, but the adapter wanted the same ID in the receipt, so every send was deferred. It now checks the size only. After that a message was accepted, filed in Sent and, by the server's log, delivered.
- **A lost reply** was simulated by dropping it in the adapter. The server had accepted the message, but its submission list was empty, so the result stayed unknown and nothing was sent again. That is the safe result D29 expects. At such a server a lost reply always ends with the user.
- **Finding a draft again** by Message-ID gave nothing, even 3 seconds later. An interrupted attempt therefore leaves its draft behind and stores another one. A server that does find it, but with another blob ID, would defer every further attempt. Since [T36](../logs/index.md) the adapter stores another draft there too.

**Setting it up:** the user needs an address in a domain with a real ending. The server rejects an identity for `example.test`, and it makes none by itself. Without a matching identity the adapter does not send.

Not covered: a token, relative addresses and subdomains (scripted only), a server that pauses, large mailboxes, and any hosted provider.

## D34 • The daemon against Dovecot and Stalwart

2026-12-22 • First run of the `aetherd` program itself with [stored accounts](../design/connections.md#accounts-in-a-session) at servers that are not ours: Dovecot 2.4.5 and Stalwart 0.15.5, set up as in D32 and D33, together in a network namespace with nothing but loopback. High confidence for this setup, none for other servers. Everything went through the commands a user has. `SSL_CERT_FILE` made the daemon trust the test certificate. The scripts are not kept.

Three accounts were added with `aetherd account add`: IMAP, JMAP with a password, and JMAP with a wrong password. Each mailbox had three messages.

|Run|Status of the three accounts|
|---|---|
|`serve`|not listed, and no login in Dovecot's log|
|`serve --sync`, certificate not trusted|`untrusted-certificate` three times|
|`serve --sync`, trusted|`synced@1`, `synced@1`, `login-refused`|
|32 seconds after a second client added a message to both|`synced@2`, `synced@2`, `login-refused`|
|after a lock, a stop and a new start|the same, so nothing was stored twice|

A lock took 11 to 16 ms with the connections open.

The status shows only a revision, and no command shows mail yet. What was stored was therefore not compared here. D32 and D33 did that for each adapter.

Not covered: sending from the program (no command queues mail), a token, a server that goes away during a session, more than one folder with mail, and any hosted provider.

## D35 • What servers without QRESYNC offer

2026-12-22 • For the [proposal](../design/uid-comparison.md) to find changes without QRESYNC. Read from public reports, source code and RFCs. No server was contacted. A research agent collected the sources. Those marked ✓ were then read again directly.

**After login:**

|Server|CONDSTORE|QRESYNC|Source|
|---|---|---|---|
|iCloud ✓|yes|yes, but see below|[MailKit #970](https://github.com/jstedfast/MailKit/issues/970) (2020), [imapflow #457](https://github.com/postalsys/imapflow/issues/457) (2026-11)|
|Gmail ✓|yes|no|[Home Assistant #155699](https://github.com/home-assistant/core/issues/155699) (2025-11)|
|Fastmail|yes|yes|[isync-devel](https://www.mail-archive.com/isync-devel@lists.sourceforge.net/msg04490.html) (2025)|
|Outlook.com|no|no|[imapsync #495](https://github.com/imapsync/imapsync/issues/495) (2025-03)|
|Proton Mail Bridge|no|no|[its source](https://raw.githubusercontent.com/ProtonMail/gluon/dev/imap/capabilities.go), development branch|

Not found for GMX, web.de, AOL and Microsoft 365. Yahoo has only undated documents.

- **This corrects D31's consequence.** iCloud lists neither before login, and the [connection design](../design/connections.md#still-open-before-a-real-account) took that for a sign that it has no QRESYNC.
- **iCloud does not confirm QRESYNC ✓.** It answers ENABLE with OK, without the `ENABLED` line of [RFC 7162](https://www.rfc-editor.org/rfc/rfc7162.html) §3.2. The adapter then works without QRESYNC. The reporter says that it works anyway. [Mailspring ✓](https://github.com/Foundry376/Mailspring-Sync/blob/master/MailSync/SyncWorker.cpp) turns it off for iCloud, because of malformed VANISHED answers and messages wrongly taken for deleted. The Apple forum thread it names could not be read.
- **Deletions and modseq ✓.** RFC 7162 §3.2 requires a new modseq for a deletion only from servers with QRESYNC. With CONDSTORE alone, an unchanged modseq does not mean that nothing was deleted.
- **Other clients** without QRESYNC: mbsync lists all flags in each run. Mailspring checks the newest 400 every 2 minutes and everything every 10. Thunderbird compares the message count and lists everything if it does not fit. Geary skips the comparison if UIDNEXT and the count did not change. Thunderbird for Android looks only at the newest messages, 25 by default.
- **Limits:** Google names [2,500 MB of IMAP download a day](https://knowledge.workspace.google.com/admin/gmail/gmail-bandwidth-limits?hl=en) for Workspace. No report of throttling over repeated flag lists was found.

**Storage, measured.** A temporary test in a copy of the tree at dea7b17, release build, encrypted profile on the laptop's btrfs disk, subjects of about 60 characters, one run beside other programs. The walk read ID and flags in windows of 1,000 with padded IDs, five times. The query plan used the existing unique index and no sorting.

|Messages|First scan|Scan again for one changed flag, with cleanup|Walk over all stored flags|Slowest window|Write one flag and one deletion|
|---|---|---|---|---|---|
|10,000|2.1 s|1.3 s|9 to 13 ms|2.1 ms|2.2 ms|
|50,000|12.1 s|7.4 s|91 to 106 ms|4.7 ms|5.1 ms|

Network time is not included. The transfer figures in the proposal are computed from a line of 41 bytes, not measured.

## D36 • Dovecot without QRESYNC

2026-12-22 • [IMAP comparison](../design/uid-comparison.md), steps 2 and 3, based on 5839d71 with the T38 changes. Dovecot 2.4.5 (0cbb641e3e) ran unprivileged with Maildir, the localhost test certificate and a synthetic account in a network namespace with only loopback. A temporary test used the [adapter](../../crates/daemon/src/mailbox/imap.rs), the daemon's pull and push functions and the encrypted store. A second client (Python imaplib) made changes and read a complete inventory of UIDs and flags. High confidence for this setup only.

For each run, start with an empty Maildir, disable QRESYNC in `imap_capability` and set CONDSTORE to `no` or `yes`. Check CAPABILITY after login and check that the stored cursor has a nonzero modification sequence number only in the second run. The first setup attempt put the test password in the wrong field. Dovecot's `passdb_static_password` fixed the fixture.

Both runs passed, including a repeat after tightening the deletion checks.

|Action|Result|
|---|---|
|Append nine messages, then poll an idle folder|All UIDs and flags matched across three-message pages. The idle checkpoint stayed unchanged.|
|Mark one message read in the second client|With CONDSTORE the next poll matched. Without it the flag stayed unchanged until the test forced the comparison interval to zero for one poll.|
|Queue an answered flag in Aether|The second client saw the flag and Aether read it back.|
|Disconnect Aether, flag four messages and expunge another|One pull restored agreement, including the deletion after a split flags report.|
|Append one and expunge another, keeping the same total|One pull found both differences.|
|Reconnect and poll again|Same inventory and unchanged checkpoint.|

The temporary harness follows [D32](#d32--the-imap-adapter-against-dovecot) and is outside the repository. The [scripted cases](../../crates/daemon/src/mailbox/tests/imap.rs) retain coverage for the wire commands and interruptions. Neither hosted providers nor large real mailboxes were tested. The daily interval and clock reversal were checked with scripted cursors.

## D37 • Answers the parser rejects

2026-12-23 • For the [proposal](../design/rejected-answers.md). Measured with imap-next 0.3.4 and imap-codec 2.0.0-alpha.10 in a temporary test in a copy of the tree, with answers written for this purpose. A research agent collected the reports. Those marked ✓ were then read again directly. No mail provider was contacted.

**What the parser does.** Each answer was followed by `* 99 EXPUNGE`. That one was read correctly every time, also after an answer over the size limit.

|Part|Rejected|Accepted|
|---|---|---|
|ENVELOPE|UTF-8 in quotes, a quote or a backslash without escape, a line break in quotes, a subject without quotes, `()` or `""` for no address, an address with 3 parts, 9 fields instead of 10, a subject of 2 MiB (over our limit)|tab in quotes, address groups, UTF-8 with a length|
|`BODY[HEADER.FIELDS (SUBJECT)]`|a NUL byte, no space before the bracket, UTF-8 in quotes|UTF-8, Latin-1, quotes, bare LF, empty, `NIL`, `<0>`, quoted or lower-case names|
|FLAGS|`]`, `[`, `%`, `(`, UTF-8, two spaces, a space at the end, quotes, `\*`|usual keywords|
|Other|UID 0, `MODSEQ (0)`, unknown items, unknown answers, `* FLAGS` with an odd flag, UTF-8 in the text of OK or in a folder name|odd PERMANENTFLAGS, unknown codes|

A line break in a quoted subject gave two rejected answers. The second one was the rest of the subject.

**Cost** on Dovecot 2.4.5, loopback, 5,000 synthetic messages with 6 Received lines and 5 recipients, second pass over the same 1,600 messages, one run:

|Request|Time per 1,000|Size per 1,000|
|---|---|---|
|ENVELOPE|32 to 88 ms|514 kB|
|Subject, at most 4 KiB|19 to 21 ms|138 kB|
|Date, from, to, subject, message ID|23 to 24 ms|447 kB|

The library writes the field name without quotes. That matters: [Tencent Exmail ✓](https://github.com/godwit-email/godwit/issues/388) and [DavMail ✓](https://github.com/kenn-io/msgvault/issues/958) send an empty header for a quoted one.

**Reports:**
- Proton Mail Bridge writes [names with raw UTF-8 ✓](https://github.com/modern-email/defects/issues/38) and [wrong escapes ✓](https://github.com/pimalaya/himalaya/issues/817) in ENVELOPE. The second one shows ENVELOPE before UID.
- iCloud does not escape [quotes in a Message-ID ✓](https://github.com/floatpane/matcha/issues/1797). One message kept that inbox from loading.
- Zoho sends [the tag `(!)` ✓](https://bugzilla.mozilla.org/show_bug.cgi?id=2087842) as `FLAGS (... (!)) UID 8476`, so with the UID last. Thunderbird logs out and starts over.
- Gmail sends [FLAGS after the header ✓](https://github.com/pewdiepie-archdaemon/odysseus/issues/3784), so the order is not fixed.
- `\*` [was seen in FLAGS ✓](https://github.com/modern-email/defects/issues/44).

**Other clients.** [neomutt ✓](https://github.com/neomutt/neomutt/blob/main/imap/message.c), [K-9 ✓](https://github.com/thunderbird/thunderbird-android/blob/main/mail/protocols/imap/src/main/java/com/fsck/k9/mail/store/imap/RealImapFolder.kt) and Thunderbird ask for header fields. Geary, Mailspring and aerc ask for ENVELOPE. The older clients give no reason. aerc shows an entry with an error for such a message.

**Reading a rejected answer.** A prototype of the proposed reader took 21 rejected answers. It gave the right UID or none, also for the Zoho log and the [mailcrane case ✓](https://github.com/mailcrane/mailcrane/issues/1994), where a flag looks like a UID. It gave none for a stray bracket, an unknown item before the UID, UID 0, and a header in quotes.

Not found: servers that ignore the size limit on a header, and a server that sends a folder name the parser rejects. High confidence for the parser, medium for how common each defect is.

## D38 • The subject header against Dovecot

2026-12-23 • [Rejected answers](../design/rejected-answers.md), based on 2112bab with the T39 changes. Same setup and steps as [D36](#d36--dovecot-without-qresync), with a third run where Dovecot 2.4.5 confirms QRESYNC. The nine first messages now include a subject with raw UTF-8, quotes and `(x] UID 9`, one folded over three lines, a message without a subject, and a subject of 10 kB. High confidence for this setup only.

|Extensions|Result|
|---|---|
|none|passed|
|CONDSTORE|passed|
|CONDSTORE and QRESYNC|passed|

In each run the inventory matched the second client after every step. Local search found the words of the odd subjects at the right message, and no message had a placeholder.

**What this does not show.** Dovecot sent nothing that the library rejects. Stepping over answers was tested only with scripts, some of them written after the public reports in D37. No hosted provider was contacted.

## D39 • Names and dates from Stalwart through mail.sock

2026-12-23 • The `aetherd` program with one stored account at Stalwart 0.15.5, set up as in D33, in a network namespace with nothing but loopback. High confidence for this setup, none for other servers. A Python client imported four invented messages and made one mailbox. A temporary test in a copy of the tree then read everything through `mail.sock`. The scripts are not kept.

- **Mailboxes:** all six came with their names, among them `Rechnungen & Öl`, and with the roles inbox, drafts, sent, trash and junk.
- **Senders and subjects** arrived decoded, such as `Jürgen <j@example.test>` and `Größe`. A message with two senders shows both.
- **Dates:** every message claimed to be from the year 2100. The order followed the time of the server.
- **Two mailboxes:** a message in both shows in both.
- **A message without sender, subject or date header** was stored with empty fields and synced like the others.

Not covered: nested mailboxes, more than a handful of messages, renaming a mailbox while the daemon runs, and any hosted provider.

## D40 • Changed flags at Dovecot and Stalwart through mail.sock

2026-12-23 • The release build of `aetherd serve --sync` with one IMAP and one JMAP account, in a network namespace with nothing but loopback. Dovecot 2.4.5 as in D36 and Stalwart 0.15.5 as in D33, with invented messages. A Python script asked for changes on `mail.sock`, and a second client read the flags from the server. High confidence for this setup, none for other servers. The scripts are not kept.

|Action|Dovecot, four runs|Stalwart, two runs|
|---|---|---|
|Star and mark as read|on the server after 1.1 to 1.2 s|1.1 s, together with an unread|
|Take a star back|0.9 to 1.1 s|not tried|
|Change a message that another client just deleted|refused after 0.9 to 1.0 s|refused after 1.0 s|
|Three changes while the server is stopped for 6.5 s|shown at once, none given up, all there within 0.3 s of the restart|not tried|
|Compare all flags at the end|same on both sides|same on both sides|

One second of each time is the wait for more changes. Dovecot ran three times with CONDSTORE and QRESYNC and once with neither. The times are from the first three runs. The fourth was only checked for the same flags at the end.

Not covered: a connection that breaks in the middle of a change (scripted in the daemon's tests), a server that is away for minutes, CONDSTORE without QRESYNC, and any hosted provider.

## D41 • Moving mail

2026-12-23 • For the [proposal](../design/moving-mail.md). Local tests with invented mail in a network namespace with nothing but loopback, and a search for what providers offer. No provider was contacted. The scripts are not kept.

**Local tests.** High confidence for Dovecot 2.4.5 and Stalwart 0.15.5 as in D33 and D36, none for other servers.

|Case|Result|
|---|---|
|Dovecot, the same `UID MOVE` again on the same connection|`OK No messages found`, one copy|
|Dovecot, again from a connection that opened the folder earlier|`NO [EXPUNGEISSUED]`, 60 of 60 with one copy|
|Dovecot, two connections at the same moment|both report success, 150 of 150 messages copied twice, none lost|
|Dovecot, connection closed right after the command, a new one looks and sends again|the message still seemed to be there, 60 of 60 copied twice|
|The same, but looking after one second|already moved, 15 of 15 with one copy|
|Dovecot, folder missing|`NO [TRYCREATE]`, nothing moved|
|Stalwart, the same `mailboxIds` change twice|same result|
|Stalwart, removing the last mailbox, or adding one that does not exist|`invalidProperties`, nothing changed|

The four cases with a second connection ran with maildir and sdbox, with the same result. The first script stopped reading at an empty line and counted nothing useful. Its numbers are not in the table.

Dovecot reports a role only for folders whose role is in its configuration. `CREATE … (USE (\Trash))` answered OK and set none. Stalwart had trash, junk, sent and drafts, but no archive.

**What providers offer**, from public reports. Medium confidence, some of it old.

|Provider|`MOVE`|UIDPLUS|Roles seen|Source|
|---|---|---|---|---|
|iCloud ✓|no|yes|`\Trash` on `Deleted Messages`, not on `Trash`|[2019 after login](https://github.com/jstedfast/MailKit/issues/852), [2026-12](https://github.com/huacnlee/omamail/issues/645)|
|Outlook ✓|yes|yes|`\Trash` on `Deleted`, none on `Archive` in [2018](https://github.com/Foundry376/Mailspring/issues/725)|[2025-03 after login](https://github.com/imapsync/imapsync/issues/495)|
|Yahoo ✓|yes|yes|not checked|[2026-02 after login](https://github.com/iroco-co/aioimaplib/issues/126)|
|Gmail|yes|yes|`\All`, `\Trash`, no `\Archive`|[list](https://gist.github.com/emersion/2c769bc1ed60a7b7945910d35b606801), [Google](https://developers.google.com/workspace/gmail/imap/imap-extensions)|
|Fastmail|yes|yes|`\Archive`, `\Trash`|[2025-03](https://www.mail-archive.com/isync-devel@lists.sourceforge.net/msg04490.html)|
|GMX|not found|not found|`\Trash` on `Gelöscht`|[2026](https://bugzilla.mozilla.org/show_bug.cgi?id=2085365)|

✓ marks extension lists that were read at the source. The rest, and the 2018 folder list, come from a research agent's summary. Nothing was found for mailbox.org.

**How long the trash is kept ✓:** [Gmail](https://support.google.com/mail/answer/7401) and [iCloud](https://support.apple.com/guide/icloud/delete-email-mm6b1a7ab7/icloud) 30 days, [Yahoo](https://help.yahoo.com/kb/SLN3518.html) 7.

**Other programs**, from the same summary: without `MOVE`, Thunderbird, K-9 and Geary copy, mark and expunge. [K-9](https://github.com/thunderbird/thunderbird-android/blob/main/mail/protocols/imap/src/main/java/com/fsck/k9/mail/store/imap/RealImapFolder.kt) and [Geary](https://github.com/GNOME/geary/blob/main/src/engine/imap/api/imap-folder-session.vala) can fall back to a plain `EXPUNGE`. Without an archive folder, Thunderbird and Geary create one, and K-9 does not. Thunderbird has a report of [duplicates after an interrupted move](https://bugzilla.mozilla.org/show_bug.cgi?id=610131).

**Not covered:** Gmail's `All Mail` as a target, a server without `MOVE`, a slow server, and any hosted provider.

## D42 • Moves at Dovecot and Stalwart through mail.sock

2026-12-23 • The release build of `aetherd serve --sync` with invented mail in a network namespace with nothing but loopback, as in D40. A second client listed every folder of the server afterwards. A small proxy stood between Aether and Dovecot and closed the connection right after it had passed on a `UID MOVE`, before the answer. High confidence for this setup, none for other servers. The scripts are not kept.

Two setups, one run each: Dovecot 2.4.5 with CONDSTORE and QRESYNC together with Stalwart 0.15.5, and Dovecot with neither extension, whose trash is called `Bin`, has the role, and stands beside a folder `Trash` without one.

|Case|Result|
|---|---|
|Three seconds after asking|gone from Aether's list, still in the inbox on the server|
|One to the trash, two to an archive that did not exist|there 11.0 and 11.3 s after asking. `Archive` was made and subscribed|
|Trash with a role beside one that only has the name|the one with the role was used|
|Undo within the 10 seconds|the message never left the inbox|
|Undo after the move|answered as too late|
|A message that another client deleted meanwhile|not counted as refused|
|Three moves whose connection broke after sending|all moved, one copy of each, none refused|
|Dovecot stopped while a move was waiting|stayed hidden, not given up, moved 0.8 and 2.1 s after the restart|
|Everything at the end|every message in exactly one folder, the same inbox on both sides|
|Stalwart, archive a message that also has a label|the label stays, the inbox is replaced by a new mailbox with the role archive|
|Stalwart, to the trash|the trash is its only mailbox|

The broken connections are the case that made two copies of every message in [D41](#d41--moving-mail), where the move was sent again.

Not covered: a server that answers only after a long time, a server without `MOVE` (scripted in the daemon's tests), Gmail's labels, and any hosted provider.

## D43 • Back from the trash at Dovecot and Stalwart

2026-12-23 • The setup of [D42](#d42--moves-at-dovecot-and-stalwart-through-mailsock) with the same two servers and the same proxy, one run each. High confidence for this setup, none for other servers. The scripts are not kept.

|Case|Result|
|---|---|
|Moved to the trash or the archive|there about 11 s after asking, and shown in Aether's other folder at most 0.1 s later|
|From the trash back to the inbox|one copy, none refused|
|The same, with the connection cut after the move was sent|one copy, none refused|
|A folder that Dovecot calls `Entw&APw-rfe`|listed as `Entwürfe`|
|Stalwart, from the archive to the trash and from the trash to the inbox|the message is only in the new mailbox|
|From the inbox to the inbox|refused at once|
|From the archive back to the inbox, added with T49|there 10.0 to 11.2 s after asking, one copy, none refused. One of the two moves at Dovecot lost its connection after it was sent. A label at Stalwart stays|
|A message in the archive that another program marked as deleted|arrives in the inbox without the mark|

Not covered: Gmail's labels and any hosted provider.

## D44 • Deleting for good at Dovecot and Stalwart

2026-12-23 • The setup of [D42](#d42--moves-at-dovecot-and-stalwart-through-mailsock), one run for each server setup and each table. A second client put the messages into the trash and listed all folders afterwards. High confidence for this setup, none for other servers. The scripts are not kept.

|Case|Result|
|---|---|
|One message deleted for good|gone from the server 10.8 and 10.9 s after asking|
|Taken back within the 10 seconds|stayed in the trash, without a mark|
|Asked for a message in the inbox|refused at once|
|Another program moves the message to the inbox before it is deleted|stays in the inbox, at both servers. At Stalwart it counts as a change that was not accepted|
|A message that another program had marked as deleted goes back to the inbox|arrives without the mark|
|Stalwart, a message in the trash and in a label|refused at once|

**Cut connections**, Dovecot with and without the two extensions. The proxy closed the connection right after it had passed on the command. A message in the same folder that another program had marked as deleted stayed there, still marked, every time.

|Cut after|Aether sent|Result|
|---|---|---|
|the marking|mark, mark, remove|gone after 12.0 and 12.5 s|
|the removal|mark, remove|gone after 11.0 and 11.1 s, found out by looking|
|both, one after the other|mark, mark, remove|gone after 12.4 and 12.5 s|

Not covered: a connection that breaks after the marking and stays broken, a server that marks but refuses to remove (scripted in the daemon's tests), a cut connection at Stalwart (scripted too), Gmail's labels, and any hosted provider.

## D45 • Parsers for message text

2026-12-23 • For the [proposal](../design/message-text.md). `mail-parser` 1.0.6 with `full_encoding` and `mailparse` 0.19.0 in a program of their own, rustc 1.99.1, release build, on the development laptop while other work was running. So times are processor time of the whole process, one run each, and small ones are noise. All mail was invented. The program is not kept.

**Damaged and unusual mail**, 20 cases. Both read the same in 11 of them: a whole message, one cut in the attachment or in the text, line ends without CR, a leading mbox line, unencoded names, encoded words in quotes, a name that is somebody else's address, ISO-2022-JP, GB18030 and an unknown charset. In two cases neither found text: a multipart message without its boundary, and one that names none. The rest:

|Case|`mail-parser`|`mailparse`|
|---|---|---|
|Only HTML|text made from it, without style and script|HTML only|
|UTF-8 without a charset|correct|garbled|
|Latin-1 without a charset|replacement characters|correct|
|Damaged base64|`Hello World`|error|
|A forwarded message|an attachment without a name|the same|
|No input, or no header|no message|an empty message|

Both keep a NUL in a subject, so Aether has to remove it.

**Hostile mail.** 30 kinds and one ordinary text in three sizes, 64 KiB, 256 KiB and 1 MiB: nested parts and messages, 100,000 and more tiny parts or headers, long lists of addresses, comments, encoded words, parameters, open tags, comments and entities in HTML, and others. Memory is the peak above the input, as a multiple of its size.

||`mail-parser`|`mailparse`|
|---|---|---|
|Slowest at 1 MiB|36 ms, nested parts|278 ms, UTF-7, about 11 times its time for 256 KiB|
|Most memory|30 times, a list of addresses at 256 KiB. At 1 MiB its own limit leaves that header out|80 times, a folded header|

**Random damage**, 50 seconds each: 1,806,850 messages with `mail-parser` and 1,601,886 with `mailparse`, and 96,768 with `mail-parser` in a debug build, which checks its own assumptions. No panic. This finds simple mistakes only. No sanitizer and no Miri were used, so it says little about the `unsafe` code.

**From the sources of the packages:** `mail-parser` has 57 `unsafe` blocks in its scanners and one module for UTF-8, and its helper `encodify` has 198, tests included. `mailparse` forbids them. Both use `encoding_rs`, which has 172. `mail-parser` adds 7 packages to `Cargo.lock`, `mailparse` 9. All are MIT, Apache-2.0, 0BSD or BSD-3-Clause.

**Security notices:** `mail-parser` has two on [its own page](https://github.com/stalwartlabs/mail-parser/security/advisories), both from December 2026. Neither was found in GitHub's global database, and the RustSec database of 2026-12-22 has no entry for the package (it has 7 for `rustls`), so `cargo audit` does not report them.

Not covered: real mail, other parsers, the time and memory of larger messages, and whether servers send a cut message as asked.

## D46 • Fetching one attachment over IMAP

2026-12-24 • Research for saving attachments, nothing is approved or built. imap-next 0.3.4, imap-codec 2.0.0-alpha.10 and mail-parser 1.0.6 in a program of their own, against Dovecot 2.4.5 on loopback without TLS. 15 invented messages with 20 attachments. The program is not kept. High confidence for the library and Dovecot, none for other servers.

**Four ways,** each compared with the original file, in pieces of at most 1000 KiB:

|Way|Result|
|---|---|
|Ask for `BODYSTRUCTURE`, then `BODY.PEEK[n]`|20 of 20 the same|
|Work out the number from the first 256 KiB, which Aether reads anyway, then `BODY.PEEK[n]`|18 of 20 the same. The other two were behind a longer attachment, so nothing was known about them yet|
|Cut the attachment out of the whole message by position|19 of 20 the same. One 8bit file got an extra CR, a mistake of the trial. A file behind a long one costs everything before it|
|`BINARY.PEEK[n]`, decoded by the server|never worked. Dovecot answers a piece with `BINARY[3]<0>`, and the library does not know the `<0>`|

- The numbers were also right with a boundary used twice, no closing boundary, bare LF, six multiparts in each other and a forwarded message.
- `BODY.PEEK[n.MIME]` gives the part's own header, so a wrong number can be noticed before anything is saved. For a number that does not exist, Dovecot sends an empty one. So parts behind a long attachment can be found by asking for the next number.
- A file of 25 MiB took 37 requests and 35.9 MB, because base64 is a third longer.

**`BODYSTRUCTURE` in the parser.** 24 of 45 answers written for this purpose were rejected. The next answer was always read correctly.

- **Rejected:** a file name with UTF-8 in quotes, with a bare quote or backslash or with a line break, a forwarded message whose ENVELOPE has one of the faults in [D37](#d37--answers-the-parser-rejects), a multipart without parts, a disposition without its `NIL`, a size of `NIL`, and more than 6 multiparts in each other.
- **Read:** UTF-8 with a length, name `NIL`, encoding `NIL`, size -1, and five messages forwarded in each other.
- One rejected answer hides every attachment of its message, and Aether already shows them from its own reading.
- Reports: [Zoho leaves out the quotes](https://help.zoho.com/portal/es/community/topic/bug-in-imap-server-protocol) of a Content-ID (undated, by a user). Seen in search results only and not opened: Exchange 2010, Yahoo, and [Stalwart](https://support.stalw.art/t/imap-bodystructure-returns-rfc-2047-decoded-mime-parameter-values-corrupting-attachment-filenames/1246), which decodes names.

**Proposal:** use the number from our own reading, check it with `[n.MIME]`, and ask for the next number for parts behind a long attachment. No `BODYSTRUCTURE`. Reading the first 256 KiB again when a file is saved costs a little traffic and avoids a new schema version.

**JMAP** needs `blobId`, which [the adapter](../../crates/daemon/src/mailbox/jmap.rs) does not ask for yet. Fastmail's download address is on `www.fastmailusercontent.com`, and an [example request](https://gist.github.com/timd/d34be1cfee9efb17723cfdd3786291e1) sends the login there. The [rule for where the secret may go](../design/connections.md) forbids that today. Changing it is a security decision for the user.

Not covered: servers other than Dovecot, a connection that breaks in the middle, a server that sends another text the second time, JMAP downloads, and speed over a real network.

**Checked again** on the same day by another session, with a new program and 15 other messages. Same parser, same Dovecot, loopback without TLS. The program is not kept.

- **29 of 29 attachments were the same as the original,** with the number from the first 256 KiB and the header of the next number for what lies behind a long attachment. 7 of the 29 were found only by the second step. Among the messages: two photos of 3 MiB, a long picture inside the text part with two files behind it, a group of files behind a long file, a forwarded message, a signed one and a mail that is nothing but a file.
- **How to look behind a long attachment:** ask for the next number beside the last part that was seen, and beside each group around it. An empty answer ends that level. If the answer is a group, look into it.
- **Decoding in pieces** gave the same bytes with pieces of 1000 KiB and of 997 bytes. What the next piece completes has to be kept: up to 3 signs of base64, or the last line of quoted-printable.
- **Traffic:** a file of 24 MiB and a small one behind it took 38 requests and 34.7 MB.

High confidence for Dovecot, none for other servers.

## D47 • Attachments over JMAP

2026-12-24 • Research for [saving attachments](../design/saving-attachments.md), nothing is approved or built. A trial with Stalwart 0.15.5 on loopback without TLS, and a research agent for the rest. Quotes marked ✓ were read again at the source.

**`Blob/get`** ([RFC 9404](https://www.rfc-editor.org/rfc/rfc9404.html#section-4.2) ✓) reads a part of a file through the normal API address. In the trial files of 9 kB, 50 kB and 6 MiB were the same as the original, with pieces of 1000 KiB and of 750,000 bytes.

- `size` is always that of the whole file ✓. `isTruncated` is true if a piece reaches past the end ✓, which is normal for the last one.
- Stalwart ignored `Range` at its download address and sent the whole file.
- The RFC sets no limit for the size of an answer, so the client has to ask for pieces.

|Server|`Blob/get`|Source|
|---|---|---|
|Stalwart|yes|trial|
|Cyrus|development branch|[source](https://raw.githubusercontent.com/cyrusimap/cyrus-imapd/master/imap/jmap_blob.c)|
|Fastmail, API token|**refused:** `403 unknownCapability`, "Disallowed capabilities for this type/client" ✓|[measured by another client](https://github.com/allodia-eu/email-calendar-sync-engine/pull/238), 2026-09|
|Fastmail, OAuth|granted ✓|the same|
|Apache James|not found|its list of methods|

**Fastmail's download address** is on `www.fastmailusercontent.com` or, by region, `phl-www.fastmailusercontent.com`. It wants the login: a request without one got 401. The same path at `api.fastmail.com` does not give the file. No other way was found.

**What other programs do:** jmap-client, go-jmap (used by aerc), Ltt.rs and mujmap send the login to the address that the server names. One tried a rule like ours and [dropped it](https://github.com/justrach/nanoui/pull/12) ✓, because it breaks Fastmail and "a server that already has the password doesn't need the trick".

The agent sent Fastmail a few requests without a login and with invented IDs. No account was used.

High confidence for Stalwart, medium for Fastmail, because it rests on one report and no account was tried.

## D48 • Saving attachments at Dovecot and Stalwart

2026-12-24 • Step 4 of [saving attachments](../design/saving-attachments.md#order-of-work). The program `aetherd` with an invented account, asked over `mail.sock` as the window asks. Dovecot 2.4.5 and Stalwart 0.15.5 with synthetic mail, in a network namespace with nothing but loopback. A small program in between speaks TLS and can hang up in the middle of an answer. For Stalwart it can also hide that the server has `Blob/get`, so that Aether uses the download address as it would at Fastmail. The scripts are in the local folder `.cargo/webkit-update/trials/files`.

18 messages with 33 files: those of [D46](#d46--fetching-one-attachment-over-imap), a forwarded message that is longer than 256 KiB with a file behind it, photos between the texts, and one without files.

||Dovecot, IMAP|Stalwart, `Blob/get`|Stalwart, download address|
|---|---|---|---|
|Files that equal the original|33 of 33|32 of 33|32 of 33|
|Three breaks inside a file of 24 MiB|same file|same file|same file|
|The server away for 3 s as well|same file|not tried|not tried|
|A star that was set meanwhile reached the server|after 1.0 s|after 1.4 s|after 1.3 to 1.5 s|
|The message was deleted meanwhile|`gone`|`gone`|`gone`|
|From the lock command to the closed connection|4 ms|4 ms|4 ms|

- **The one wrong file** is the last one of a message without its closing line. Stalwart hands it out as undecoded base64, 68,426 instead of 50,001 bytes, and says so in the list too.
- **A number that does not exist** gets an empty answer from Dovecot, not an error. The window therefore calls an empty file of unknown length damaged.
- **One file at the download address is one download,** 33 for 33 files, and four after three breaks.

High confidence for these two servers, none for others. Not covered: a real network, Fastmail, a server that sends another text the second time, and files beyond 24 MiB.

## D49 • The first sync with Gmail

2026-12-24 • The first contact with a hosted provider ([ADR-0024](../decisions/ADR-0024-first-hosted-account.md)). An existing account with a few thousand mails from several years, for reading only. The build of [T57](../logs/index.md), IMAP with an app password, on the development laptop and its usual connection. Two scripts asked the running daemon over `mail.sock` and printed only counts. They are not kept.

- **Login, folders and roles** worked at the first try, without an entry in the log. Inbox, drafts, sent, junk, trash, all and flagged were recognized. `Important` came without a role, because Aether does not know it.
- **All mails and all texts were there within 9 minutes** of the start, those of `All Mail` and `Important` included. None was cut off, unreadable or given up.
- **Every subject and sender was readable,** none was empty or undecoded, and every time was plausible.
- **Texts that look odd:** fewer than 10. One is empty although there is HTML, one has broken signs, two contain HTML tags, two contain something like base64. Whether Aether or the sender is at fault was not looked at.
- **`All Mail` has every mail of the inbox again,** with the same sender, subject and text each time. So everything was fetched and stored twice.
- **Size:** about 1 kB of text per mail in the middle, and an encrypted profile of about 28 MB with both copies. The daemon used 25 MB of memory, 15 s of processor time for the sync, and about 0.4 % of one core when idle.

**This corrects a worry:** the 256 KiB per message of the [design](../design/message-text.md) are only the upper limit. Most mail is far smaller. The traffic itself was not measured.

The window opened on the user's own `dwl` and showed the list.

High confidence for this account. Not covered: every kind of change, attachments, a lost connection, a day of use, a large mailbox, and a comparison with Gmail's website.

## D50 • Building a message

2026-12-24 • Two builders in a throwaway program outside the repository, with invented input: that of `lettre` 0.11.26 (feature `builder`) and `mail-builder` 2.0.2 without default features. What they built was read back with `mail-parser` 1.0.6 and compared. Not kept.

|Input|`lettre`|`mail-builder`|
|---|---|---|
|`Bcc:` behind a line break in a subject, a name, a file name|no new header|no new header|
|The same in an address|refused|no new header|
|The same in an ID of `References`|no new header|**a new `Bcc` header**|
|A `Bcc` that was set on purpose|left out|written, from its source|
|Long subjects with umlauts, emoji and Japanese, a name with quotes and commas|equal|equal|
|A subject that looks encoded, such as `=?utf-8?q?fake?=`, or begins with a space|changed|changed|
|Text with umlauts, in Japanese, one line of 3,000 characters, lines of dots, spaces at the end|equal, but for a line break added at the end of some|equal|
|Three file names, one with quotes and `;`, one in Japanese|name and content equal|name and content equal|
|60 long references|folded, all came back|folded|
|Longest line of all this|77 characters, 7-bit|77 characters, 7-bit|
|A file of 35 MiB|47.9 MiB in 111 ms|47.9 MiB in 12 ms|
|New packages for Aether|3: `email-encoding`, `mime`, `quoted_printable`|1|
|Security notices that `cargo audit` knows|yes|none, although its [list of changes](https://github.com/stalwartlabs/mail-builder/blob/main/CHANGELOG.md) names such fixes|

- **Can a stranger use the hole in `mail-builder`?** `mail-parser` hands on an ID with a lone carriage return, spaces, NUL or a folded line in it (`a\rBcc: …\r@c`). It cannot contain a line break without a space behind it, because that ends the header. What a server makes of the rest was not tried.
- `cargo audit` found nothing in the 64 packages of the program against 1,691 notices.
- **From the source of `lettre`:** it writes the date in UTC, so the time zone does not leak. Without an ID from us it would write `localhost`.

High confidence for these inputs. Not covered: random input, and what other mail programs show.

## D51 • Sending while things break

2026-12-24 • The real daemon with a local Dovecot 2.4.5, an invented SMTP server and a local Stalwart 0.15.5, all in a network of their own. 14 mails to one person each were queued per run. At each point the connection was cut, the daemon killed (`SIGKILL`) and Aether locked, once each. After that the script started and unlocked it again, and pressed "send again" for mail that had surely not left. It never did so for unclear mail. Then it counted what the servers have.

|Run|Points|Broken|Done|Unclear, of these arrived|
|---|---|---|---|---|
|SMTP, before the content|greeting, `EHLO`, login, sender, recipient, `DATA`|18|14|0|
|SMTP, from the content on|in the content, at its end before and after the server took it, after its answer, a lock while the answer is on its way|13|4|10, 4|
|The copy over IMAP|before, in the middle of and after `APPEND`|9|14, two of them without a copy|0|
|JMAP|before and after the upload, the draft and the submission|18|8|6, 3|

**No mail arrived twice, and no copy was in Sent twice.** Every mail that was called done had arrived. Where the outbox says "unclear", both cases occurred, so it is right to ask the user.

- **An answer that comes during a lock** is still kept. That mail was done and not unclear.
- **The two mails without a copy** had three broken tries each, which is the limit. There really was none in Sent.
- **JMAP left 6 drafts** on the server.
- **Stalwart does not deliver a mail to its own sender,** if the copy in Sent has the same Message-ID (`message-ingest.duplicate` in its log). It answers with success. Who writes to themselves there finds the mail only in Sent.

**Two faults of Aether at Stalwart,** both corrected:

- Stalwart refuses a recipient such as `x@example.test` with `invalidProperties`, but leaves out `newState`, which RFC 8620 §5.3 asks for. Aether called that "nobody knows whether it arrived". A refusal now counts without it, a success does not. For `Email/set` Stalwart does send it.
- The copy in Sent was not marked as read. Over IMAP it was.

**A profile of the last build (v9) in the new one:** 30 mails with text were synced by the old program from the Nix store. The new one opened the profile in 1 to 3 s, without the server, and all texts were equal. A reply to all then went only to the sender, as the window says. With the server, one question filled in `Reply-To`, `Cc` and the conversation. The old program refuses the new profile, and `profile.v9.db` is there.

High confidence for these servers. Not covered: a hosted provider, several recipients with different fates in the middle of a crash (a unit test does that), a power failure, and a disk that is full.

## D52 • New mail over IDLE and the event source

2026-12-25 • The real daemon (debug build) with a local Dovecot 2.4.5 and a local Stalwart 0.15.5 from the pinned nixpkgs, as a normal user in a network with nothing but loopback, in a cloud container and not on the laptop. Program before: 31f11b7. A second client in Python added mail and set flags over IMAP. A proxy between the daemon and the servers counted, cut and froze connections. All data was invented. The scripts are not kept.

**How long it takes,** from the moment the server had it, in one run of 55 seconds each:

|What|Before, one value|Now|
|---|---|---|
|New mail in the list, IMAP|25.9 s|1.51 to 1.53 s, 8 mails|
|New mail in the list, JMAP|25.9 s|1.01 to 1.03 s, 10 mails|
|Its text|the same moment|at most 0.02 s later|
|A flag of the other client, IMAP and JMAP|28.3 s|1.51 to 1.53 s and 1.01 to 1.03 s|
|A star of the user reaches the server|1.0 s|1.0 s|

The one value before is not an average. It depends on when the last look was, with 30 seconds as the worst case. Of the 1.5 seconds with Dovecot, one is Aether's wait for more changes. The rest was not traced here. A probe on the laptop without Aether found it later the same day: Dovecot 2.4.5 itself tells an idling connection only after 0.50 s, in 4 of 4 cases (a new mail, two at once, a flag, a removed mail).

**What an idle account costs** in 60 seconds, inside TCP, with TLS:

|Account|Writes|Bytes up|Bytes down|New connections|
|---|---|---|---|---|
|IMAP before|4|204|1,056|0|
|IMAP now|10|404|2,167|0|
|JMAP before|2|722|662|0|
|JMAP now|4|1,204|1,197|1|

The new connection is the one for requests, because the event source keeps the first one. In 172 seconds it stayed at one. The daemon used 30 ms of processor time in 60 seconds, before and now, with both accounts. The clock for that has steps of 10 ms.

**When things break:**

|What|Result|
|---|---|
|Connection cut, 1 s later a new mail|there after 26 s, with the next look, and the account shows no error|
|IMAP connection frozen, 1 s later a new mail|there after 36 s: 26 until the look, 10 until the silence counts|
|The mail after that|1.5 and 1.0 s again|
|12 locks while listening|10.2 to 11.6 ms, and all mail that came meanwhile is there after the unlock|
|172 s in which only pings came over JMAP|the next mail after 1.03 s|

**What Stalwart 0.15.5 does:**

- It answers the event request at once. That it [hangs until the first event](https://support.stalw.art/t/bug-jmap-eventsource-connection-hangs-indefinitely-on-valid-authorization/927) did not happen here. Aether could stand it, which a scripted server tests.
- **It names the ping interval in milliseconds:** `{"interval": 30000}`, as [reported](https://support.stalw.art/t/jmap-event-source-reports-interval-in-ms-instead-of-seconds/887). RFC 8620 has seconds there. Aether does not read it.
- A wish for a ping every 5 seconds became 30.

**A change of the user over JMAP** took 10 writes instead of 8. A flag change always starts a new session, and the event request has to be opened again with it.

**Mistakes of the trial:** the proxy first had another port than the one Stalwart names in its session, and Aether rightly refused to go there with the login. Dovecot wanted IPv6, which the container has not. The old program needed so long for each mail that one run ended too early.

High confidence for these servers. Not covered: a hosted provider, Dovecot without QRESYNC in this trial (scripted only), a server that really hangs up after some minutes of `IDLE`, a laptop that slept, and a large inbox.

## D53 • Changes and sending at Gmail

2026-12-26 • The first changes at a hosted provider ([ADR-0024](../decisions/ADR-0024-first-hosted-account.md#changed-on-2026-12-26-the-same-account-for-changes-too)). The account of [D49](#d49--the-first-sync-with-gmail) with its real mail, the build of 4b1f6ba, IMAP and SMTP with an app password, on the laptop and its usual connection. The script `.cargo/gmail-trial/try.py` sent three mails from the account to itself, one with a file of 3 MB, and changed only those. It ran against a local Dovecot first, beside 40 other mails that were the same afterwards. One run each.

|What|Result|
|---|---|
|The profile of the old build|became v10, and the account was up to date again without an error|
|Sending|all three arrived once, with one copy in Sent, which Gmail made itself|
|From "Gmail has taken it" to the line in the list|4.2, 1.2 and 2.6 s, so `IDLE` works there|
|Star and read, on and off|taken. Read back from `All Mail`, which is only looked at every 30 s|
|Archive|the mail is in `Archive`, `All Mail` and Sent, and not in the inbox|
|Delete|it is only in the trash, and gone from `All Mail` and Sent|
|Back to the inbox from both|everything as before|
|Delete for good|gone from every folder, `All Mail` included|
|A move until it shows in the other folder|23 and 17 s. 10 of them are the wait for taking it back, the rest is a look at all folders|
|Changes that Aether gave up|none|
|**The list of files of the mail with 3 MB**|**never worked,** 9 of 9 tries|

**Why the list of files failed.** Aether asks for `BODY.PEEK[3.MIME]` to find out whether something follows a long file ([D46](#d46--fetching-one-attachment-over-imap)). Gmail answers `NO` if there is no such part. Aether took that for a broken connection. How this was found, without the password: a mail without a file worked, part 2 of the long one worked, and part 3 failed. The socket was in `FIN-WAIT-2` afterwards, so Aether had closed it and not Gmail. Only `NO` does that in the code. The text of the answer was not seen.

This hit every mail longer than 256 KiB with a file as the last part that is seen, so nearly every mail with a photo. Corrected in 46606c7.

**Again with the correction,** the same mail on the same day: the list came, and the file of 3,000,000 bytes was the same as the one that was sent. It took 5 pieces and 9.4 s. Gmail kept the Message-ID that Aether had given the mail.

High confidence for this account. Not covered: a refused recipient, a full account, a day of use, a suspend, other networks, and more than one mail at a time.

## D54 • A star without a network at Gmail

2026-12-29 • The user asked for the reconnect check and confirmed that the one account left in the trial profile is the approved one ([ADR-0024](../decisions/ADR-0024-first-hosted-account.md)). T72 on the laptop. The new step `offline` of `.cargo/gmail-trial/try.py` sent mail a from the account to itself, turned Wi-Fi off for 2 minutes, starred a meanwhile, and sent mail b two minutes after Wi-Fi was back. One run. A script beside it recorded `aetherd status` and the Wi-Fi state.

|What|Result|
|---|---|
|Star without a network|stored and shown at once. The copy in `All Mail` did not have it|
|Star after the reconnect|**not at Gmail within 2 minutes.** It was in `All Mail` and the starred folder at the next look, 3 min 24 s after Wi-Fi was turned on|
|Mail b|asked for 2 minutes after the reconnect, in the inbox 64.5 s later. Mail a needed 17.4 s with a network. Both include the 10 s for taking it back|
|State of the account while Wi-Fi was off|**`synced` for the whole 2 minutes.** The window calls that "up to date"|
|Changes that Aether gave up|none, and nothing was there twice|

**Why it was late.** Wi-Fi went off about 3 s after mail a had arrived, most likely while Aether was still looking at the other folders. A whole call has a limit of 5 minutes (`CALL_LIMIT`), and nothing limits the silence inside it. Only the first command of a round, the start of `IDLE` and its end have a short one. So a call that waits for a dead connection holds up the account, its changes and its sending until the 5 minutes are over. The times fit that: they end at about 05:24:10, and the star and mail b came between 05:23:18 and 05:24:39. The limit was [known](../design/provider-interface.md#order-of-work) for a silent server. That a lost Wi-Fi is enough was not.

High confidence for what was seen, medium for the cause: it comes from the code and the times, no trace was taken. Not covered: Wi-Fi that goes off while Aether is idle, where the design expects about 40 s until it is noticed, a mail from somebody else that arrives meanwhile, a suspend, and several hours of `IDLE`. This run does not test the full scan of T72.

## D55 • The same with a limit on silence

2026-12-29 • The trial of [D54](#d54--a-star-without-a-network-at-gmail) again, with the build of 2fe04dd ([T74](../logs/index.md#t74--a-limit-on-silence-in-a-call)). The same account, laptop, Wi-Fi and script, one run. Wi-Fi went off at the same point, right after mail a had arrived.

|What|T72 (D54)|T74|
|---|---|---|
|Aether notices that Wi-Fi is off|not in 2 minutes|after 60.0 s|
|Account up to date after Wi-Fi was turned on|not measured, it had shown `synced` all the time|27.2 s|
|Star in `All Mail` and the starred folder|not in 2 minutes, there after 3 min 24 s|27 s|
|Mail b until it is in the inbox, with the 10 s for taking it back|64.5 s|18.5 s|
|Changes that Aether gave up, or doubled|none|none|

Of the 27 s, 3 were Wi-Fi itself, 16 the wait for the next try (`backoff-6`, at most 32 s) and 8 the login and a look at all folders.

The 60.0 s are the limit on silence. An idle connection would have been given up after at most 40 s. So the call that was running when Wi-Fi went off was the cause in D54 too, which was only a conclusion from the code before.

High confidence for this account. Not covered: Wi-Fi that goes off while Aether is idle, a longer outage, where the wait for the next try grows to a minute, a mail from somebody else that arrives meanwhile, a suspend, several hours of `IDLE`, and a server that is really slow.

## D56 • A star right before a suspend at Gmail

2026-12-29 • The user asked for it. The build of 2fe04dd, the account and the laptop of [D55](#d55--the-same-with-a-limit-on-silence), Wi-Fi on. The new steps `sleep` and `woke` of the local `try.py` starred a mail of their own and asked logind for the suspend 0.03 s later, before Aether sends a change (it waits a second for more). A script outside the desktop app recorded the state. The laptop woke by a timer after 179 s of real sleep (`deep`), with the lid open. One run.

|What|Result|
|---|---|
|State right after waking|`locked`, as [ADR-0016](../decisions/ADR-0016-session-lock.md) wants it|
|Wi-Fi|connected 4 s after waking|
|The star at the first look after the unlock|stored, and not at the server yet|
|The star in `All Mail`|5 s after that look, about 10 s after the unlock|
|Account up to date|9.9 s after the unlock|
|Changes that Aether gave up, or doubled|none|

Aether fetches nothing between waking and the unlock, because it is locked. So a connection that died during the sleep cannot matter: the lock has closed it.

High confidence for this laptop. Not covered: closing the lid instead of asking logind, a sleep of many hours, a mail that is being sent or a file that is being fetched at that moment, and waking up without a network.

## D57 • 20,000 mails at Dovecot, with a user who does not wait

2026-12-29 • [Folders that take turns](../design/folder-turns.md), step 4. The packages of T74 and of T77, `serve --sync` with a profile of its own, in a network namespace with only loopback. Dovecot 2.4.5 with maildir, the test certificate and invented mail: 300 in the inbox, 50 in `Work`, 20,000 in a folder behind them. Dovecot had read all headers once before. A small proxy counted the connections, held answers back, limited their speed and cut connections. A second client watched the server. One run each, unless noted.

|What|T74|T77|
|---|---|---|
|First sync, nobody does anything (two runs each)|11.1 and 10.9 s|11.0 and 11.0 s|
|A star during the scan, until it is at the server|10.6 s, only after the scan|0.1 s|
|24 more stars during the scan|not tried|half within 0.1 s, the slowest 0.2 s|
|The text of an opened mail during the scan|not measured|0.1 s|
|Connections|1|1|

With answers 0.2 s late and 100 KB/s, so that a scan takes long:

|What|T74|T77|
|---|---|---|
|First sync, nobody does anything|43.1 s|49.7 s|
|A star during the scan|not measured. It waits for the end|0.6 s, then 30 more: half within 2.0 s, the slowest 2.8 s|
|The text of an opened mail|as the star|3.2 s|
|A move, with its 10 s|as the star|11.5 s|
|A new mail in the inbox|as the star|28.8 s|
|First sync with all of that|not measured|109.7 s|
|Connections|1|1|

**Rough:** 17 stars and 2 moves, two cut connections and two locks, all during the scan, while the second client starred, deleted and added mail in the folder that was being scanned. Once with QRESYNC, and once without it, as at Gmail. Each time every folder had the same mail and the same flags on both sides, all stars were there, and each moved mail was in the trash once.

What it shows:

- What the proposal asked for is met: a star within 3 s, at most 10 % more time for the scan here, and no new connection because of an interruption.
- **With slow answers the scan took 15 % longer.** Each of the 20 parts costs a round trip.
- **Each interruption costs a slow server up to one part again,** about 2 s here. Somebody who stars a mail every few seconds doubles the time of the scan.
- **A move is refused while the trash is not known yet,** in the first sync of an account until its folder had its turn. That was so before. At Gmail the trash now comes before `All Mail`.
- A star waits behind a move in the same folder for up to 10 s, as [designed](../design/moving-mail.md).

High confidence for Dovecot in this setup. Not covered: Gmail, JMAP with a real server, the window, and several thousand mails with gaps between their UIDs at a real server (scripted in the daemon's tests).

## D58 • A star in the middle of an ordinary look at Gmail

2026-12-29 • [Folders that take turns](../design/folder-turns.md), step 5. The user asked for the rollout and this test. The approved trial account, first with the package of T74 and then with that of T77. The new step `look` of the local `try.py` waits for the start of a look, stars or unstars a mail of its own in the inbox after the inbox had its turn, and waits until `All Mail` shows it. That folder is read anew from Gmail, so the star was there by then. Requests are counted from the moments at which the kernel had something on its way to port 993, without any content.

|What|T74|T77|
|---|---|---|
|Star or unstar 1.3 to 1.4 s into a look, until it is read back|34.9 s (one try)|7.6, 8.0, 6.9 and 8.3 s|
|Second request after it, which is the star itself|not recorded|sent after 0.8 and 0.9 s (two tries)|
|An ordinary look without a change|12 requests, 5.1 and 5.5 s ([before](../design/folder-turns.md#problem))|13 and 12 requests, 5.4 and 4.8 s|
|The look with the star in it|17 requests, 7.9 s|21 to 27 requests, 9.6 to 13.1 s|
|Changes that Aether gave up|none|none|

- **That the second request is the star** follows from the order in the code and was not seen on the wire, which is encrypted.
- `All Mail` comes last in a look now, so reading the star back takes until the end of the look. The star itself is there earlier.
- **Why a look with a star is longer:** at Gmail a change of one mail seems to count as a change of every folder, so each folder after it is asked what changed. T74 probably did that in the next look. A short look at the inbox follows as well, because the star was sent after the inbox had been read.
- The rehearsal at a local Dovecot, with every answer 0.45 s late, took 35.4 s with T74 and 4.1 s with T77. Dovecot counts changes per folder, so nothing more was asked there.

High confidence for this account. Not covered: a full scan at Gmail, an opened mail and a move during a look there, and a slow or broken network.

## D59 • Opening, moving and a lost network at Gmail

2026-12-29 • The user asked for the checks that D58 and D55 had left open. The same approved account, laptop and package (T77). Two new steps of `.cargo/gmail-trial/try.py`, `visit` and `idle`, acted only on four mails that they sent themselves. Both were tried at a local Dovecot first.

**An opened file and a move during an ordinary look**

|What|When|Until|
|---|---|---|
|File of 300 kB opened|while Aether only waits|6.4 s|
|The same|1.6 s into a look|6.8 s|
|The same|1.3 s into a look|4.3 s|
|Move from the inbox to the trash|its 10 s ended 2.4 s into a look|read back 4.4 s later|
|Move from the trash to the inbox|its 10 s ended at the edge of a look|read back 5.8 s later|

The file was unchanged each time. So a look does not hold up either of them any more. The second move does not show this, because it missed the look.

**Wi-Fi goes off while Aether only waits**

|What|Off for 13 s|Off for 101 s|
|---|---|---|
|Aether notices|not at all, nothing broke|after 31 s, and says so|
|Wi-Fi itself is back after it was turned on|3.6 s|32.6 s|
|A new mail, sent after that|in the list 5 s after Gmail had taken it|in the list 39 s after Wi-Fi was back|
|The first round after the reconnect is over|—|56 to 65 s after Wi-Fi was back|
|Changes that Aether gave up|none|none|

- **31 s fits the design,** which expected about 40 s at most for an idle connection.
- **The wait for the next try** is 30 to 60 s after so many failures, and does not grow further. It is probably most of the 39 s, which was not measured apart. Aether does not know that the network is back.
- **The first round was longer than in D55,** where login and round took 8 s. Here it went on for at least 17 s after the inbox was done. It is not known why. A mail had just arrived, and then Gmail counts every folder as changed (D58). At the local Dovecot T74 and T77 took the same, 14.6 and 14.5 s with 17 requests each, so T77 is not the likely cause.
- **`fetching` shows after every reconnect,** not only before the first sync, as [T78](../logs/index.md#t78--rollout-of-t77-and-the-star-at-gmail) says.

High confidence for what was seen, one run each. Not covered: a full scan at Gmail, several hours of `IDLE`, a mail from somebody else during the outage, and a Wi-Fi that stays connected but passes nothing on.
