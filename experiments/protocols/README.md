# Protocol trials

Independent Cargo workspace with a separate lockfile. Uses the repository's pinned Nix shell. From the repository root run

```sh
nix develop
cd experiments/protocols
cargo test --locked -j 2
cargo fmt --all -- --check
cargo clippy --profile test --tests --locked --no-deps -- -D warnings
cargo audit
```

The first build downloads dependencies. Tests use synthetic data, in-memory scripts and loopback-only servers for JMAP and SMTP. Set NO_PROXY=127.0.0.1 when using a proxy. Add --offline after fetching for isolated reruns. The Pimalaya watcher characterization describes behavior of a pinned version. A passing characterization can represent a reason to reject that behavior.

Run `NO_PROXY=127.0.0.1 cargo test --locked --offline --test jmap` for the [JMAP batches and download trial](tests/jmap.rs). D15 demonstrates that the client buffers more than the synthetic limit. D16 uses the same locked reqwest version directly to test early disconnect, incomplete responses, failed writes and JSON decoding after a bounded read. The blob sink discards bytes. No attachments are saved.

Run `cargo test --locked --offline --test smtp` for the synthetic SMTP scripts. They bind IPv4 loopback on ephemeral ports. One child exits after a final 250 reply and leaves a synced three-recipient status record in a temporary directory for the parent to check and remove.

See [evaluation and limitations](../../.agents/research/protocol-trials.md). The main application build excludes this workspace.

D17 runs in the same JMAP test target. It exercises a read-only shared account with one method per request. A passing characterization also confirms that jmap-client 0.4.5 loses typed Mail details for a null mailbox depth.

D18 uses the same target. The server changes session state between Email/changes and Email/get. The reader discards that page, fetches the session again and gets one chance to replay with tighter limits. Other scripts cover account removal, lost Mail access, unusable settings, incomplete discovery and repeated changes.

Run `NO_PROXY=127.0.0.1 cargo test --locked --offline --test jmap set::` for [D19](tests/jmap/set.rs). These loopback trials model read/unread flag updates, partial receipts, stale state and a lost response. The pinned keyword-removal test passes when the builder emits false. The wire trial sends null explicitly.

D20 extends the same `set::` tests. After a truncated Email/set response, three scripted Email/get responses exercise one queued edit per message. The server checks the ID list on each read. Stale and malformed response fixtures cover revision checks and atomic rejection.

Run `NO_PROXY=127.0.0.1 cargo test --locked --offline --test jmap set::checks::` for [D21](tests/jmap/set/checks.rs). A simulated clock drives up to three reads after an uncertain flag update. The scripts cover throttling, partial confirmation, cancellation and stopping for review without repeating the write.

D22 extends `set::checks::`. A JSON string models the saved episode record. The scripts restart the process, lock during a wait and during each read, and load damaged records. Spent reads and the remaining server wait must survive every reload. D23 saves the Email/set claim through a hook before the request leaves, so a lock mid-write reloads Unknown intents and allows only reads. D24 runs with maxObjectsInGet 1, so each round needs two Email/get requests. The scripts throttle and lock partway through a round and remove or zero the limit.

D25 adds [`set::checks::throttle::`](tests/jmap/set/throttle.rs). One clock per login holds the server's pause. The scripts throttle sync, a flag write and session rediscovery in turn, and any connection during the pause fails the test.

D26 extends the same tests with Retry-After dates, measured from the response's Date header with httpdate.

Run `cargo test --locked --offline --test contract` for D27. It drives JMAP and IMAP models through one page contract into the real encrypted store, with random edits, lost pages and resets. It needs the Nix shell for SQLCipher.
