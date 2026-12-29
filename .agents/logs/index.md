# Verification log • 2026-12-22

T1 local inspection [E1](../context.md). Sandbox DNS failed, direct public GETs succeeded outside sandbox with [exceptions](../research/index.md). Bulk research model unavailable. Primary sources checked directly. RustSec archive matched by crate directory only. No lockfile, runtime, tests, benchmark, OAuth registration or real mailbox checks. No application build attempted.

T2 • 2026-12-22 • high confidence local execution, flake.lock and crates/core. An offline registry shell attempted a source bootstrap and was interrupted. Used cached Cargo to generate Cargo.lock and online Nix substitutes for the pinned tools. Standalone audit warned about missing registry index. Final nix develop path:. -c cargo audit completed without that warning, 1673 advisories and zero external Cargo dependencies.

Rust 1.99.1 in nix develop path:. passed cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked -- -D warnings and cargo test --workspace --locked (1 unit, 3 integration). nix flake check path:. -L, nix build path:. --no-link --print-out-paths and repeat with --rebuild passed. Nix compared outputs successfully for ic1c44i4jx36baz967iqbip7phangnhx-aether-core. Local reproducibility only. Recheck on a second host and add disk crash tests when storage is approved.

T3 • 2026-12-22 • high confidence local execution. User authorized scripted IMAP and JMAP recovery fixtures following T2. Rust 1.99.1 in nix develop path:. passed cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked -- -D warnings, cargo test --workspace --locked (8 tests including 4 new), cargo audit (1673 advisories), nix flake check path:. -L and nix build path:. --no-link --print-out-paths including --rebuild. Matching Nix output gfyfvj102n8yx9f8kisr83zy2chkyn2d-aether-core. [Limits and adapter follow-up](../testing/sync-scenarios.md).

T4 • 2026-12-22 • user authorized isolated protocol evaluation. [D3–8](../research/protocol-trials.md) records source evidence, failed feature combination, characterization and peak RSS. With the root Nix shell, experiments/protocols passed cargo test --locked --offline (8), cargo fmt --all -- --check and cargo clippy --profile test --tests --locked --offline --no-deps -- -D warnings. Cargo audit scanned 252 entries with 1673 advisories and two maintenance warnings. Root fmt, workspace Clippy with warnings denied, locked tests (8), audit, nix flake check path:. and nix build path:. --no-link passed, reusing T3 output. No real accounts, encrypted storage or release benchmarks.

T5 • 2026-12-22 • [reproduction command](../../experiments/storage/README.md) passed on pinned SQLCipher 4.21.0 and SQLite 3.54.1. [E2–5](../research/encrypted-storage.md) records conditions and limits. CLI-only disposable trial. No application code or dependency changes.

T6 • 2026-12-22 • [isolated Rust storage experiment](../../experiments/storage/README.md) passed formatting, Clippy with warnings denied in both configurations, three cipher tests and two SQLite controls. Cargo audit scanned 21 entries against 1673 advisories without reported issues. Feature trees and ldd checked as recorded in [E6](../research/encrypted-storage.md). Root locked tests passed, nix flake check path:. and nix build path:. --no-link reused the T3 output. No release build of the experiment or real user data.

T7 • 2026-12-22 • high confidence local verification. Nix dev shell passed cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked -- -D warnings, cargo test --workspace --locked (8 core, 5 storage), cargo audit (23 entries, 1673 advisories, no findings). ldd on the storage integration binary resolved libsqlcipher.so 4.21.0. Negative tests intentionally produce native page authentication diagnostics. nix flake check path:. --cores 2 -L and nix build path:. --no-link --print-out-paths, repeated with --cores 2 --rebuild, passed and matched s4zy0kwnjfhmw0i1r2krmwl8q25r5yg8-aether-storage. Both libraries and the SQLCipher license are present. [Coverage and gaps](../testing/sync-scenarios.md). No live mail or deployment.

T8 • 2026-12-22 • user authorized synthetic daemon work by directing continuation of the service proposal. Root Nix dev shell passed cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked -- -D warnings, cargo test --workspace --locked (8 core, 5 storage, 3 daemon), cargo audit (24 entries, 1673 advisories, no findings). nix flake check path:. --cores 2 -L and nix build path:. --no-link --print-out-paths passed. Release binary ldd confirmed libsqlcipher.so 4.21.0. With private temporary XDG paths the built binary initialized, started locked, unlocked, reported 1=synced@1 2=backoff-1 and then both synced@1 after four seconds without a client. The server disconnected a stalled one-byte request within five seconds. Explicit lock and stop returned locked. [Coverage and limits](../testing/sync-scenarios.md).

T8 rebuild • nix build path:. --no-link --cores 2 --rebuild --print-out-paths passed the Nix output comparison for vazp0c0crx625lzfg0rkic9dw21f73la-aetherd. No test daemon remained running.

T9 • 2026-12-22 • re-verification of the uncommitted T8 tree before review. The root Nix dev shell passed cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked -- -D warnings and cargo test --workspace --locked (8 core, 5 storage, 3 daemon). This run skipped cargo audit, nix flake check and nix build because no sources or dependencies changed. [W1–8](../findings/daemon-review.md) is a source review only, with no new tests.

T10 • 2026-12-22 • the user approved fixing W4–6 in crates/daemon. The root Nix dev shell passed cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked -- -D warnings and cargo test --workspace --locked (8 core, 5 storage, 5 daemon: 3 unit, 2 process). It also passed cargo audit (24 crate dependencies, 1673 advisories, no findings), nix flake check path:. --cores 2 and nix build path:. --no-link --cores 2 → 76n9wazvxf87cqfk7p2x84r4z9450ryb-aetherd. Manual run of the built binary with private scratch XDG paths: a wrong passphrase reported "wrong passphrase or damaged profile", a second unlock reported "already unlocked", then status, stop and exit 0. No rebuild comparison. EMFILE was not exercised as a process test.

T11 • 2026-12-22 • W7 local check: `nix develop path:. -c sqlcipher :memory:` reported cipher_version 4.21.0 community, and `cipher_memory_security` was 0 before and after `PRAGMA key`. A research delegate read the SQLCipher v4.21.0 source, changelog and API docs for the rest; its results are listed in [W7](../findings/daemon-review.md). The [lock and cancellation proposal](../design/lock-and-cancellation.md) is documentation only, with no code changes or builds.

T12 • 2026-12-22 • [ADR-0005](../decisions/ADR-0005-lock-and-cancellation.md) implemented after user approval. Tokio 1.55.0 is in the daemon with rt, sync and time only. It adds two crates to the normal build, tokio and pin-project-lite. The lockfile grew from 24 to 31 entries because tests also use Tokio's net feature. The root Nix dev shell passed cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked -- -D warnings, cargo test --workspace --locked (8 core, 5 storage, 11 daemon: 8 unit, 3 process) and cargo audit (1673 advisories, no findings). The daemon tests passed three more times in a row. nix flake check path:. --cores 2, nix build path:. --no-link --cores 2 and the same with --rebuild passed → pc461hm27d56b28jqxl7dpailr6xv7ga-aetherd. Manual run of the built binary: `aetherd lock` took 5 ms behind 16 stalled control clients, one sample.

T12 measurement • i5-4300U, release build, 20 staged pages per size, one run, other load not controlled. Command: cargo test --release --locked -p aether-storage --test profile -- --ignored --nocapture. Page commit median/max: 50 × 8 KiB 91/218 ms, 125 × 8 KiB 325/571 ms, 500 × 8 KiB 1333/2423 ms. First publish: 1,000 messages 47 ms, 2,500 156 ms, 10,000 639 ms. Synthetic text with a 50,000-word vocabulary, so real mail will differ.

T13 • 2026-12-22 • the user approved a storage interrupt for W2. The root Nix dev shell passed cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked -- -D warnings, cargo test --workspace --locked (8 core, 5 storage, 12 daemon: 9 unit, 3 process) and cargo audit (no findings). nix flake check path:. --cores 2, nix build path:. --no-link --cores 2 and --rebuild passed → by710qfdlngg3n9fzln08pwgrn52gv3w-aetherd. The new test passed five times in a row: lock took 5.3 ms in the middle of a transaction that took 6.3–6.5 s when left to finish. With the interrupt call removed, the same lock took 6.3 s and the test failed.

T13 measurement • same host, command and caveats as T12, one run. Replacing an indexed inventory: 1,000 messages of 8 KiB 2.5 s, 2,500 7.8 s, 10,000 28.6 s ([W9](../findings/daemon-review.md)).

T14 • 2026-12-22 • [W9 design and results](../design/inventory-replacement.md), isolated experiments/storage via nix develop --impure --file shell.nix. Sandbox blocked the Nix cache lock, rerun with cache access passed. SQLCipher EXPLAIN confirmed both per-ID plans. cargo test --locked --offline --test replace passed the fixed scenario and 150 model histories. [Release command](../../experiments/storage/README.md#w9-inventory-replacement) passed all eight final inventory checks. cargo fmt --all -- --check and cargo clippy --locked --offline --all-targets -- -D warnings passed (Clippy also with --no-default-features). cargo test --locked --offline --test linkage passed 3, cargo test --locked --offline --no-default-features passed 2. cargo audit --no-fetch found no issues in the cached database. Root workspace checks, flake check and build skipped as T14 changes only the isolated experiment and documentation.

D15 • 2026-12-22 • [JMAP loopback](../research/protocol-trials.md#d15--jmap-batches-and-download-limits) in experiments/protocols, nix develop --offline --no-write-lock-file with NO_PROXY=127.0.0.1. The first test build required removing a Debug derive because Checkpoint omits Debug. cargo fmt --all -- --check, cargo test --locked --offline -j 2 (18 passed, one IMAP RSS measurement ignored) and cargo clippy --profile test --tests --locked --offline --no-deps -j 2 -- -D warnings passed. cargo audit --no-fetch reported the existing chrono and pin-utils maintenance warnings. No application changes or root build.

D16 • 2026-12-22 • [Bounded reads](../research/protocol-trials.md#d16--bounded-jmap-response-bodies) in experiments/protocols via nix develop --offline --no-write-lock-file with NO_PROXY=127.0.0.1. cargo tree --locked --offline -i reqwest -e features --depth 2 confirmed reuse. cargo fmt --all -- --check, cargo test --locked --offline -j 2 (21 passed, one IMAP RSS measurement ignored) and cargo clippy --profile test --tests --locked --offline --no-deps -j 2 -- -D warnings passed. cargo audit --no-fetch retained the chrono and pin-utils maintenance warnings. No root build for the isolated probe.

D17 • 2026-12-22 • [Shared-account tests](../research/protocol-trials.md#d17--shared-accounts-and-small-jmap-limits) in experiments/protocols via nix develop --offline --no-write-lock-file with NO_PROXY=127.0.0.1. A benchmark guard initially matched a compiler path. After rechecking, cargo fmt --all -- --check, cargo test --locked --offline -j 2 (24 passed including 8 JMAP, one IMAP RSS measurement ignored) and cargo clippy --profile test --tests --locked --offline --no-deps -j 2 -- -D warnings passed. cargo audit --no-fetch retained the chrono and pin-utils maintenance warnings. No root build for this isolated trial.

T15 • 2026-12-22 • [ADR-0006](../decisions/ADR-0006-lock-follow-ups.md) core dumps. `aetherd` sets PR_SET_DUMPABLE and RLIMIT_CORE to 0 first in main. The process test now expects PermissionDenied when reading /proc/<pid>/environ of the serving daemon, and a 0/0 core limit. The environ check failed before the change. The root Nix dev shell passed cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked -- -D warnings and cargo test --workspace --locked (8 core, 5 storage, 12 daemon). nix flake check path:. --cores 2 passed, and its log shows the daemon process tests ran in the build sandbox. nix build path:. --no-link --cores 2 → fb99n39r9z8059lscx2biwmc0yw4kxkh-aetherd. Manual check with that binary and private scratch XDG paths: after SIGABRT there was no core file in /var/lib/systemd/coredump and no coredump journal entry. A SIGABRT to sleep, as control, produced both. Host: kernel 7.3, systemd 262, core_pattern @@/run/systemd/coredumpd/kernel, fs.suid_dumpable 2. The pipe-handler case that the limit covers was not tested. No dependency change, so cargo audit and --rebuild were skipped. One test assertion first printed the child's inherited environment on failure; it no longer prints the result.

T16 • 2026-12-22 • [W9 cleanup batches](../design/inventory-replacement.md#t16-cleanup-batches). replace.rs gained REPLACE_CLEANUP, REPLACE_AUTOCHECKPOINT and REPLACE_AUTOMERGE, cleanup percentiles and a timed final checkpoint. From experiments/storage in its Nix shell, cargo fmt --all -- --check, cargo clippy --locked --offline --all-targets -- -D warnings (also with --no-default-features) and cargo test --locked --offline passed (3 linkage, 2 replace, 1 ignored measurement). Ten release measurement runs over six settings took 10:41–10:53, with REPLACE_N=5000 REPLACE_CLEANUP=1 REPLACE_EXTERNAL_ONLY=1. A sampler logged load and rustc every 5 s: no rustc in 134 samples, load 3.0–6.6. A browser started at about 10:47, and 3.6 GB of swap was in use. One run per setting, except one repeat of the default.


D18 • 2026-12-22 • [Session recovery](../research/protocol-trials.md#d18--jmap-session-rediscovery). After the W9 benchmark cleared, ran nix develop --offline --no-write-lock-file with NO_PROXY=127.0.0.1 in the isolated protocols workspace. cargo fmt --all -- --check, cargo test --locked --offline -j 2 (26 passed including 10 JMAP, one IMAP RSS measurement ignored) and cargo clippy --profile test --tests --locked --offline --no-deps -j 2 -- -D warnings passed. cargo audit --no-fetch retained the chrono and pin-utils maintenance warnings. No root build for this experiment.

D19 • 2026-12-22 • [Email/set](../research/protocol-trials.md#d19--jmap-flag-updates-and-partial-results) in experiments/protocols via nix develop --offline --no-write-lock-file with NO_PROXY=127.0.0.1. cargo fmt --all -- --check, cargo test --locked --offline -j 2 (33 passed including 17 JMAP, one IMAP RSS measurement ignored) and cargo clippy --profile test --tests --locked --offline --no-deps -j 2 -- -D warnings passed. cargo audit --no-fetch retained the chrono and pin-utils maintenance warnings. No root build for the isolated experiment.

D20 • 2026-12-22 • [Lost reply](../research/protocol-trials.md#d20--flag-readback-after-a-lost-reply), experiments/protocols via nix develop --offline --no-write-lock-file with NO_PROXY=127.0.0.1. cargo fmt --all -- --check, cargo test --locked --offline -j 2 (35 passed including 19 JMAP, one IMAP RSS measurement ignored) and cargo clippy --profile test --tests --locked --offline --no-deps -j 2 -- -D warnings passed after replacing the simulated late receipt with fresh reads. cargo audit --no-fetch retained the chrono and pin-utils maintenance warnings. No root build for the isolated trial.

T17 • 2026-12-22 • [W9 implemented](../design/inventory-replacement.md#t17-implementation) as schema v2 after the user dropped the 0.5 s condition. The root Nix dev shell passed cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked -- -D warnings and cargo test --workspace --locked (8 core, 8 storage: 4 unit and 4 integration, 12 daemon: 9 unit and 3 process). nix flake check path:. --cores 2 passed, and nix build path:. --no-link --cores 2 → mqi4w53a9y3i1yg4ng58isxbp1gy50av-aetherd. Each of four deliberate mutations to the staging and cleanup SQL failed the model test. Measurement, release build, one run, cargo test --release --locked -p aether-storage --test profile -- --ignored --nocapture: replacing an indexed inventory took 1.3 ms at 1,000 messages, 1.3 ms at 2,500 and 1.9 ms at 10,000 (T13: 2.5 s, 7.8 s, 28.6 s). The deletion work moved to cleanup turns, measured in T16. Page commits matched T12 within noise: medians 100, 354 and 1430 ms for 50, 125 and 500 messages. Another agent held a claim for protocol work during the run and its activity was not sampled. cargo audit and --rebuild were skipped because no dependency changed.


D21 • 2026-12-22 • [Bounded reads](../research/protocol-trials.md#d21--bounded-flag-reconciliation), experiments/protocols via nix develop --offline --no-write-lock-file with NO_PROXY=127.0.0.1. An explicit module path fixed the initial rustfmt lookup failure. cargo fmt --all -- --check, cargo test --locked --offline -j 2 (39 passed including 23 JMAP, one IMAP RSS measurement ignored) and cargo clippy --profile test --tests --locked --offline --no-deps -j 2 -- -D warnings passed. cargo audit --no-fetch retained the chrono and pin-utils maintenance warnings. No root build for the isolated trial.

T18 • 2026-12-22 • [W7](../findings/daemon-review.md) `cipher_memory_security`, measurement only (ADR-0006). The sqlcipher shell on `:memory:` read 0, accepted ON (read 1, also after keying), and then ignored OFF (still 1). replace.rs gained REPLACE_MEMSEC=1, which sets the pragma on a probe connection before any profile opens and prints the value read back. Release runs from experiments/storage, in the order off, on, off, on, 11:22–11:31, with REPLACE_N=5000 REPLACE_BATCH=25 REPLACE_CLEANUP=1 REPLACE_EXTERNAL_ONLY=1 (full ID turnover, batched cleanup, skewed text). A sampler found no rustc in 106 samples, load 2.1–3.4. Off, then on: scan of 40 pages 11.9–13.2 s then 28.0–30.6 s, slowest page 658–830 ms then 1110–1323 ms, cleanup total 14.9–16.5 s then 23.8–28.1 s, cleanup median batch 27–32 ms then 64–69 ms, p95 210–232 ms then 278–332 ms, publish 1–5 ms in both, median warm search 252–267 ms then 254–260 ms before cleanup and 167–174 ms then 170–174 ms after. cargo fmt --all -- --check and cargo clippy --locked --offline --all-targets -- -D warnings passed in the experiment shell. The probe's schema mirrors schema v2 with one scope, not the full store.

D22 • 2026-12-22 • [Reconciliation state](../research/protocol-trials.md#d22--reconciliation-state-across-restart-and-lock), experiments/protocols via nix develop path:. with NO_PROXY=127.0.0.1. cargo fmt --all -- --check, cargo test --locked --offline (42 passed including 26 JMAP, one IMAP RSS measurement ignored) and cargo clippy --profile test --tests --locked --offline --no-deps -- -D warnings passed. Three deliberate mutations (saved wait ignored on reload, no save before a read, spent reads reset on reload) each failed `cargo test --locked --offline --test jmap set::checks::` and were reverted. cargo audit not run, no dependency change. No root build for the isolated trial.

D23 • 2026-12-22 • [Write claim](../research/protocol-trials.md#d23--saving-the-flag-write-claim), experiments/protocols via nix develop path:. with NO_PROXY=127.0.0.1. cargo fmt --all -- --check, cargo test --locked --offline (44 passed including 28 JMAP, one IMAP RSS measurement ignored) and cargo clippy --profile test --tests --locked --offline --no-deps -- -D warnings passed. Two deliberate mutations (no save before the write leaves, refused write overwrites the record) each failed `cargo test --locked --offline --test jmap set::checks::` and were reverted. The first draft saved after an oversized refusal and was fixed. cargo audit not run, no dependency change. No root build for the isolated trial.

D24 • 2026-12-22 • [Chunked rounds](../research/protocol-trials.md#d24--chunked-flag-readback-rounds), experiments/protocols via nix develop path:. with NO_PROXY=127.0.0.1. cargo fmt --all -- --check, cargo test --locked --offline (48 passed including 32 JMAP, one IMAP RSS measurement ignored) and cargo clippy --profile test --tests --locked --offline --no-deps -- -D warnings passed. Five deliberate mutations (a read per request, round progress unsaved, Retry-After ignored per chunk, no per-chunk settlement, zero limit accepted) each failed `cargo test --locked --offline --test jmap set::checks::` and were reverted. cargo audit not run, no dependency change. No root build for the isolated trial.

T19 • 2026-12-22 • [ADR-0007](../decisions/ADR-0007-outgoing-mail.md) step 1: outbox storage and schema v3 ([design](../design/submission.md#step-1-implemented--t19--2026-12-22)). The root Nix dev shell passed cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked -- -D warnings and cargo test --workspace --locked (8 core, 13 storage: 8 unit and 5 integration, 12 daemon). nix flake check path:. --cores 2 passed, and nix build path:. --no-link --cores 2 → 15450sr5iz0fv4lpp3swv66rgl9gkpzy-aetherd. The random outbox test is seeded and reached 67 crashes while sending, 32 resends after unknown and 19 accepted finals. Each of four deliberate mutations made tests fail: recovery leaving `sending` recipients queued, a claim taking unknown recipients, a 250 final reply deferring, and deleting the bytes while a recipient is unknown. cargo audit was skipped because no dependency changed.

T20 • 2026-12-22 • Outbox attempt bound after interruptions, a defect in T19. A claim counts the attempt before anything is sent, and recovery kept an exhausted recipient `queued`, so after 8 locks or crashes before the 354 reply it was never claimed again and `SendAgain` returned Conflict. Reproduced through the public API in a scratch crate (claims=8, state Queued, Conflict). Recovery now defers exhausted recipients, which also repairs rows already in that state. The new test failed with the statement disabled and passed with it. The root Nix dev shell passed cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked -- -D warnings and cargo test --workspace --locked (8 core, 14 storage: 9 unit and 5 integration, 12 daemon). cargo audit was skipped because no dependency changed. nix flake check and nix build run with the step 2 change that follows.

T21 • 2026-12-22 • [ADR-0007](../decisions/ADR-0007-outgoing-mail.md) step 2: the outbox task in the daemon ([design](../design/submission.md#step-2-implemented--t21--2026-12-22)). The first run of the 40 MB lock test took 3.1 s for a reply that came after 0.7 s. A scratch timing of each storage call (debug build, one run, idle host) put 0.95 s of `end_attempt` at 40 MiB, against 5 ms for `begin_content`, so byte deletion moved to cleanup turns. The same lock then took 756 ms. The root Nix dev shell passed cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked -- -D warnings and cargo test --workspace --locked (8 core, 14 storage, 20 daemon: 17 unit and 3 process). nix flake check path:. --cores 2 passed, and nix build path:. --no-link --cores 2 → 99dpdrhfavzk43777v499bfly5rjhwyk-aetherd (built on the configured remote builder). Seven deliberate mutations in scratch copies each made a test fail or hang: no grace, content acknowledged during the grace, content sent without its commit, events handled before submissions, no fallback for replies outside the protocol, and the interrupt shield removed on either side. The lock test alone did not catch a missing shield, so a direct test was added. cargo audit was skipped because no dependency changed.

T22 • 2026-12-22 • First concurrent use of SQLCipher. Three storage tests failed together in Store::create with a generic SQLite error while the host was loaded. A probe with four threads opening their first database at process start failed in 4 of 400 and later 8 of 700 processes, with SQLCipher logging "sqlcipher not initialized". With a one-time open before it, 0 of 400 and 0 of 700 failed. SQLite reports itself initialized before SQLCipher's own setup has finished. `preflight`, which every way of opening a profile calls, now lets one open finish first. The daemon opens one store at a time, so only tests were known to be affected, and the failure is an error, never an unencrypted file. No regression test, because a single process shows it only about 1% of the time. The checks are those of T23.

T23 • 2026-12-22 • ADR-0007 step 3, the SMTP transport over TLS with lettre 0.11.26 ([design](../design/submission.md#step-3-implemented--t23--2026-12-22)). Root Nix dev shell: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and the workspace tests passed (8 core, 14 storage, 24 daemon). `cargo audit` found nothing in 111 packages. `nix flake check path:.` and `nix build path:.` passed on the remote builder and ran the same tests (`nlv2y3ivbk7mxwj6cp6982x6sq9w6kwk-aetherd`, 2.9 MB binary, 73.0 MiB closure). Seven deliberate faults were each caught: plaintext without STARTTLS, any certificate accepted, no size check, a 250 kept after DATA was refused, a refused login retried, no progress check, and the final reply given the block limit. The last three were repeated after the final test change, the first four were not. Failures on the way: the time limit test failed twice under load, because its server could not read 17 MB within the limit, so the server now sets the pace. The first Nix build failed, because the nixpkgs Cargo hook demands a shared AWS-LC. The flake now builds the crate's own copy, and the built binary exports none of its names. Not tested: a real server, and the limits at their real values.

T24 • 2026-12-22 • Password accounts in the encrypted profile, schema v4 ([ADR-0008](../decisions/ADR-0008-account-passwords.md)). Root Nix dev shell: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and the workspace tests passed (8 core, 17 storage, 26 daemon). `nix flake check path:.` and `nix build path:.` passed on the remote builder. `Cargo.lock` did not change, so `cargo audit` was not repeated. The process test adds two accounts with the real binary, queues mail in the profile, and sees the daemon connect with implicit TLS and with STARTTLS. The canary test finds no address, host, user or password in the profile's files. Eight deliberate faults were each caught: removal that ignores unfinished mail, keeps the sent record or deletes another account's message, control characters accepted, TLS kinds swapped, accounts not loaded at unlock, the user name ignored, and a problem shown for the wrong account. A ninth, for reused ids, broke the schema itself and proves nothing. The tests check that rule directly. Not tested: a real server, or a stored account all the way to an accepted message, because the test server's certificate is not in the system store.

D25 • 2026-12-22 • [Login-wide pause](../research/protocol-trials.md#d25--one-pause-for-the-whole-login), experiments/protocols via nix develop path: with NO_PROXY=127.0.0.1. cargo fmt --all -- --check, cargo test --locked --offline (53 passed including 37 JMAP, one IMAP RSS measurement ignored) and cargo clippy --profile test --tests --locked --offline --no-deps -- -D warnings passed. Nine deliberate mutations, listed in the entry, each failed `cargo test --locked --offline --test jmap set::checks::` in scratch copies. The first draft never cleared an ended pause and was fixed. cargo audit not run, no dependency change. No root build for the isolated trial.

D26 • 2026-12-22 • [Retry-After dates](../research/protocol-trials.md#d26--retry-after-dates), experiments/protocols via nix develop path: with NO_PROXY=127.0.0.1, after cargo clean in all three workspaces. cargo fmt --all -- --check, cargo test --locked --offline (54 passed including 38 JMAP, one IMAP RSS measurement ignored) and cargo clippy --profile test --tests --locked --offline --no-deps -- -D warnings passed. cargo audit with a fresh database (256 packages) retained the chrono and pin-utils maintenance warnings. Four deliberate mutations each failed `cargo test --locked --offline --test jmap set::checks::` in a scratch copy. No root build for the isolated trial.

T25 • 2026-12-22 • Build output moved off the system disk, by the user's request ([rule](../../AGENTS.md)). Cause: `nix flake metadata path:.` alone copied 823 MB into the store, 793 MB of it experiments/protocols/target. A plain `nix develop` left no copy of the tree there. Commands in current docs no longer use `path:`. Older log entries keep the commands that were run. A local, untracked .cargo/config.toml sets target-dir on an external disk for all three workspaces. From there cargo test --locked --offline passed in experiments/protocols (54, one ignored), the root workspace (8 core, 17 storage with one measurement ignored, 26 daemon) and experiments/storage (5, one measurement ignored). With an unmounted path Cargo stopped with permission denied. nix flake check --no-build evaluated. nix build and the full flake check were not run, because no code changed.

D27 • 2026-12-22 • [Adapter contract trial](../research/protocol-trials.md#d27--one-page-contract-over-the-real-store), experiments/protocols via nix develop with NO_PROXY=127.0.0.1. cargo fmt --all -- --check, cargo test --locked --offline (57 passed: 38 JMAP, 3 contract, 16 other, one IMAP RSS measurement ignored) and cargo clippy --profile test --tests --locked --offline --no-deps -- -D warnings passed. cargo audit --no-fetch (database fetched for D26) retained the chrono and pin-utils maintenance warnings. Eight deliberate mutations failed the trial in scratch copies. One survived until the test checked epochs, and one was first caught for the wrong reason and rewritten. No root build, because no application code changed.

T26 • 2026-12-22 • Schema v5 ([ADR-0009](../decisions/ADR-0009-adapter-contract.md), [contract](../design/provider-interface.md#what-storage-provides)): release, folder binding, saved pause, check progress, and marks apart from the text. In nix develop, cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked --offline -- -D warnings and cargo test --workspace --locked --offline passed (8 core, 21 storage with one measurement ignored, 26 daemon). In experiments/protocols with NO_PROXY=127.0.0.1, fmt, clippy --profile test --tests --no-deps -- -D warnings and 57 tests passed, with the IMAP RSS measurement ignored. cargo audit --no-fetch found nothing in the root workspace and the known chrono and pin-utils warnings in the trial. nix flake check --cores 2 passed, and nix build --no-link → h1aivnryx6lvvhb90mnxl4hha2a70f7r-aetherd. Seven deliberate faults in a scratch copy each failed a test. One, marking a message whose row only waits for cleanup, first survived and got its own case. Release measurement of page_and_publish_commit_time, v4 and v5 alternating, two runs each, load about 6: a page of 125 × 8 KiB took 379 and 380 ms median on v4, 387 and 401 ms on v5. That is within the noise, so the separate text table has no visible cost here. The gain of a marks-only change was not timed: a test proves that it does not write the text. A copy of the tree elsewhere builds to the same file names in the shared target folder and replaces the binaries, so copy a binary out before comparing versions.

T27 • 2026-12-22 • The [adapter contract](../design/provider-interface.md) in the daemon, and refused changes in schema v6 ([ADR-0010](../decisions/ADR-0010-refused-changes.md)). In nix develop, cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked --offline -- -D warnings and cargo test --workspace --locked --offline passed (8 core, 22 storage with one measurement ignored, 32 daemon). cargo audit --no-fetch found nothing. In experiments/protocols with NO_PROXY=127.0.0.1, fmt, clippy --profile test --tests --no-deps -- -D warnings and 54 tests passed, with the IMAP RSS measurement ignored and the two known audit warnings. nix flake check --cores 2 passed, and nix build --no-link → d1vylnblm5phsl4akisydlpi8rifyj5m-aetherd. The D27 models moved to the daemon's mailbox tests and drive the real sync task: 60 accounts gave 309 expired positions, 442 lost pages and 631 split deltas, and every one matched its server at the end. Eleven deliberate faults in a scratch copy each failed a test. Two, both leaving out a reconnect, first survived, because the moved models no longer lost their history between two pages and rarely had long reports. Not measured: speed, and the lock latency while a page of real size commits through the new path.

T28 • 2026-12-22 • [Loopback JMAP](../research/protocol-trials.md#d28--jmap-in-the-daemon-tests). Reviewed 4a7db49 with Claude Code and confirmed the schema version, intent queries and read accounting against the source. Before pushing that commit, the workspace passed fmt, Clippy and 62 active tests. For the adapter, `nix develop --offline --no-write-lock-file` and `cargo check --offline -p aetherd --tests -j 2` resolved the dev-dependencies. A fresh `cargo audit` found no issues in 143 packages against 1,683 advisories. An intermediate test build lacked comparison derives and Clippy caught imports before the related tests were added. Both were fixed. All seven `cargo test -p aetherd --bin aetherd --offline --locked mailbox::tests::wire` tests passed.

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`, `cargo test --workspace --locked --offline` (8 core, 22 storage, 39 daemon passed, one storage measurement ignored) and `cargo audit --no-fetch` passed. `nix flake check --cores 2 --no-write-lock-file` passed including the same 69 tests. `nix build --no-link --print-out-paths --cores 2 --no-write-lock-file` returned `/nix/store/myxbhcfacq04hnhwc8pz41rh9lm8ahqq-aetherd`. The filtered source matched the crates and lockfile and contained no target directory. The Nix release compilation excluded all three added dev-dependencies. No live server, JMAP TLS, performance run or independent rebuild.

T29 • 2026-12-22 • [JMAP submission](../research/protocol-trials.md#d29--jmap-submission) at base 4ce5ddd, x86_64-linux, Nix 2.35.6, rustc 1.99.1, Cargo 1.99.0, cargo-audit 0.23.0. In `nix develop --offline --no-write-lock-file`, `cargo check --workspace --all-targets --offline --locked` passed. The first 12 tests in `cargo test -p aetherd --bin aetherd --offline --locked mailbox::tests::wire` passed, including the saved pause after reopening the encrypted store. A new regression test first failed because a rate-limit rejection deferred only the current message. Now the login also pauses. A rate limit with no creation receipt leaves the send unknown. All 13 wire tests passed after the fix.

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and `cargo test --workspace --locked --offline` passed (8 core, 22 storage, 45 daemon, one storage measurement ignored). A fresh `cargo audit` and the final `cargo audit --no-fetch` found no issues in 143 packages against 1,683 advisories. `cargo tree -p aetherd -e normal --locked --offline` excluded reqwest, serde_json and httpdate. The filtered Nix source matched the workspace manifests, lockfile and crates and had no target directory.

`nix flake check --cores 2 --no-write-lock-file` passed with the same 75 tests. `nix build --no-link --print-out-paths --cores 2 --no-write-lock-file` returned `/nix/store/kz6d2xajingz88kimmlc3249xaawy17z-aetherd`. The checks and build shared a derivation. No independent rebuild, performance measurement, live provider, JMAP TLS or process kill during JMAP evidence lookup. The existing outbox process-exit and lock-grace cases passed.

T30 • 2026-12-22 • [Loopback IMAP](../research/protocol-trials.md#d30--imap-in-the-daemon-tests) and a stalled queue in the sync driver, at base 4946653. Three new driver cases first failed: a write that ended in `NotSent(Expired)` or `NotSent(Protocol)` stopped its folder from syncing, and a folder that broke the protocol stopped the folders after it. All pass after the fix. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and all 52 `cargo test -p aetherd --bin aetherd --locked --offline` tests passed. `nix flake check` passed with 86 tests (8 core, 22 storage, 56 daemon, one storage measurement ignored) and a release build → l2ydzzv97g8p13dzbpx7brghlw75q98m-aetherd, on the remote builder. A fresh `cargo audit` found no vulnerabilities in 158 packages and one warning, chrono unmaintained (RUSTSEC-2026-0543), through the test-only imap-next. Three deliberate adapter faults each failed a test. Not run: experiments/protocols, which is unchanged. Not measured: speed, memory, large folders or any real server.

T31 • 2026-12-22 • Schema v7, the first migration and pauses that end ([ADR-0011](../decisions/ADR-0011-connections.md)), at base e5a03dc. `nix flake check --cores 2 --no-write-lock-file` passed with 89 tests (8 core, 25 storage, 56 daemon, one storage measurement ignored) and a release build → di4b3gdd613dhh939zqhcnqvckqc0aqa-aetherd, on the remote builder. `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` passed. A fresh `cargo audit` found no vulnerabilities in 158 packages and the known chrono warning. No new packages.

**Migration.** A test builds a v6 profile with rows in every table and a write-ahead log as after a crash. It checks that a failed copy and a failed change both leave v6 as it was, that a migrated profile has the tables of a new one, and that restoring the kept copy and migrating again gives the same result. By hand, a profile made by the v6 daemon was unlocked by the new one, refused by the old one, and read by the old one again after restoring the copy.

**Deliberate faults.** Leaving removed words in the search index, and ignoring a clock that was set back, each failed a test. Skipping the explicit move of the write-ahead log did not, because closing the database does the same. It stays for its checked result.

**Measured once** on the development laptop, release build, 10,000 synthetic messages of 8 KiB, 153 MB: unlock with migration 7.3 s, plain unlock 0.4 s, removing the account 31.9 s.

**Found.** `profile.db-wal` can remain after a lock, in v6 too, because the lock interrupts SQLite's last cleanup. The next unlock reads it, so nothing is lost. It matters when a copy is restored by hand.

Not tested: a killed process or lost power during the migration, a full disk, and a profile too large for the 15 s that `aetherd unlock` waits.

T32 • 2026-12-22 • One TLS configuration for IMAP and JMAP, and a status for a certificate that is not trusted ([design](../design/connections.md#one-tls-policy)), at base cff80f6. `nix flake check --cores 2 --no-write-lock-file` passed, and its build ran 92 tests (8 core, 25 storage, 59 daemon, one storage measurement ignored) → lamfccgwxbdhllk733f0vn712smnnkvr-aetherd, on the remote builder. The built source equals the committed one. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and a fresh `cargo audit` passed, with the known chrono warning. The installed daemon has the same 71 third-party packages as before, without ring.

**Connecting** was tested on loopback with a trusted certificate, one for another name, an expired one, an empty authority store, the system's store, a server without TLS, one that closes and one that stays silent. By hand, `SSL_CERT_FILE` pointed the same code at a file with the test certificate: TLS 1.3 and 1.2 connected, TLS 1.1 did not, and a missing file gave `Untrusted`. No public server was contacted.

**Deliberate faults.** Not looking inside `io::Error` for the reason, not clearing the problem after a later attempt, and ignoring a saved pause at unlock each failed a test.

**Correction to T31.** Its pause test did not check that the next session stays quiet, because the scripted server it used records no calls. The code was right. The test now fails if the pause is ignored.

Not tested: a network that intercepts TLS, and a server with several addresses of which only some have a valid certificate.

T33 • 2026-12-22 • IMAP over TLS with a password login ([design](../design/connections.md#imap-login)), at base 3c50f10. `nix flake check --cores 2 --no-write-lock-file` passed, and its build ran 95 tests (8 core, 25 storage, 62 daemon, one storage measurement ignored) → fp1pzg7bj12xwmmg7dwwwphha7rx8xjn-aetherd, on the remote builder. The built source equals the committed one. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and a fresh `cargo audit` passed, with the known chrono warning. The installed daemon still has 71 third-party packages and does not contain imap-next.

**Tests.** All IMAP tests, including the two with random faults, now use TLS and log in. New ones cover each answer to the password, a second challenge, a greeting that is not OK, a server without AUTH=PLAIN, login without SASL-IR, QRESYNC listed only after the login, a certificate for another name (the server receives nothing), and a kept connection that went silent.

**Deliberate faults.** Answering a second challenge, accepting PREAUTH, sending the password without AUTH=PLAIN, stopping the account over a passing refusal, not reading the capabilities again, and waiting 5 minutes on a dead connection each failed a test. Without `max_level_off` the adapter does not compile.

**Real server.** [D32](../research/protocol-trials.md#d32--the-imap-adapter-against-dovecot): Dovecot 2.4.5 on loopback, with and without QRESYNC.

Not tested: a hosted provider, a suspended computer (only a silent server), and flushing TLS data that the socket did not take at once.

T34 • 2026-12-22 • JMAP over TLS with discovery and login ([design](../design/connections.md#jmap-discovery-and-login)), at base 835e878. `nix flake check --cores 2 --no-write-lock-file` passed, and its build ran 102 tests (8 core, 25 storage, 69 daemon, one storage measurement ignored) → cv1apvnj74a1bfjx49j8cjb0aj17gm3q-aetherd, on the remote builder. The built source equals the committed one. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and the same 102 tests in `nix develop` passed. A fresh `cargo audit` found no vulnerabilities in 172 packages and the known chrono warning. The lockfile gained the 14 packages that the design expected. The installed daemon still has 71 third-party packages, without reqwest, imap-next or ring.

**Tests.** All JMAP tests now use TLS, and the scripted server checks the login on every request. New ones cover which addresses may get the login, redirects and their limit, addresses relative to where the session was found, Basic and Bearer, 401 at discovery and during a session, a missing or changed primary account, a certificate for another name (the server gets no request), and a session kept from the last round.

**Deliberate faults** in a scratch copy each failed a test: a subdomain check without the dot, a redirect followed unchecked, an address resolved against the wrong base, an upload without the login, no short limit on a kept session, a change sent on a kept session, evidence from another account, a stored draft of another size, and the old demand for the same blob ID. The limit for one call was 20 seconds instead of 5 minutes in that copy. The first version of the evidence test could not have noticed its fault and was rewritten.

**Real server.** [D33](../research/protocol-trials.md#d33--the-jmap-adapter-against-stalwart): Stalwart 0.15.5 on loopback. It found that no message could be sent there, which is fixed.

Not tested: a hosted provider, a token at a real server, a host with several addresses, and a suspended computer (only a silent server).

T35 • 2026-12-22 • Stored accounts sync over IMAP and JMAP, on request ([design](../design/connections.md#accounts-in-a-session)), at base cb77fda. `nix flake check --cores 2 --no-write-lock-file` passed, and its build ran 104 tests (8 core, 25 storage, 71 daemon, one storage measurement ignored) → ajsrfvmhngfd7gwb6mfs1qq9df90xj56-aetherd, on the remote builder. The built source equals the committed one. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and the same 104 tests in `nix develop` passed. A fresh `cargo audit` found no vulnerabilities in 172 packages and the known chrono warning. The lockfile did not change. The daemon went from 71 to 112 third-party packages, the 41 that the design expected, without ring. `max_level_off` is still set for tracing. The program grew from 6.6 to 9.7 MB.

**Tests.** One session now holds an IMAP, two JMAP and an SMTP account beside the synthetic ones, made by the same function as in the daemon. It checks that both kinds sync, that a token stays a token, that an IMAP account sends through its own login, and that a pause during a JMAP send holds the sync too. A process test adds such accounts, checks what `account add` refuses and how `list` shows them, and then that `serve` contacts neither server while `serve --sync` contacts both.

**Removed:** the checks that no account is given twice and that a shared login has a mailbox. Account ids are the table's key and the synthetic ones are reserved, and a shared login can no longer be made without its mailbox.

**Deliberate faults** in a scratch copy each failed a test: a separate login for sending over JMAP, a token used as a password, an IMAP account that cannot send, a session without the synthetic accounts, syncing without being asked, and the two user names swapped.

**A test that failed on a busy computer.** The first version of the session test failed in one of two full local runs. Its scripted server gave up after 10 seconds, and deriving the profile's keys took 14 to 18 seconds under load, while the sync itself needs 0.2. The profile is now prepared first and the test waits longer. It failed three times out of three under that load before, and passed four out of four after. The limits of the daemon did not change.

**Real servers.** [D34](../research/protocol-trials.md#d34--the-daemon-against-dovecot-and-stalwart): the program itself against Dovecot and Stalwart on loopback.

Not tested: a hosted provider, a token at a real server, many accounts at once, and memory use with the new libraries.

T36 • 2026-12-22 • Another draft when a JMAP send is tried again ([design](../design/submission.md#step-4--loopback-jmap-submission)), at base 30c1e4e. `nix flake check --cores 2 --no-write-lock-file` passed, and its build ran 105 tests (8 core, 25 storage, 72 daemon, one storage measurement ignored) → 63ky0ig23jj6hhv3y9n6z5mqd79bksh4-aetherd, on the remote builder. The built source equals the committed one. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and the same 105 tests in `nix develop` passed. A fresh `cargo audit` found no vulnerabilities in 172 packages and the known chrono warning. The lockfile did not change.

**Tests.** One checks which draft is used: an exact one among several, or a new one if the blob, mailbox or keyword differs or the server's limit keeps a draft from being compared. The other checks when nothing is submitted: a draft that was already submitted, more than 64 drafts, a draft that was not asked for, and a server that refuses a second message with the same Message-ID.

**Deliberate faults** in a scratch copy each failed a test: the old rule, a limit of one draft, no check for an earlier submission, that check only for the compared drafts, no limit on the drafts per request, a draft that was not asked for, and accepting any blob, any mailbox or a missing draft keyword. Two of them passed at first, because an attempt that went on wrongly found no server and was deferred as well. The test now also checks the reason.

**How the tests ran.** Built once, then as separate programs in two groups with four threads in total, instead of one after another with `cargo test`.

Not tested: a real server. Stalwart did not find drafts by Message-ID in D33, so it would not reach the new code.

T37 • 2026-12-22 • Comparison with the stored messages, step 1 of [finding changes without QRESYNC](../design/uid-comparison.md), at base e4a8354. `nix flake check --cores 2 --no-write-lock-file -L` passed with 110 tests (output r4ac5blb1dfswbb6wmk1fbryq5v4z3q8-aetherd), and its source equals the committed one. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and the same 110 tests in `nix develop` passed. `cargo audit` found no vulnerabilities in 172 packages, only the known chrono warning. The lockfile and the schema did not change.

**Tests.** The new IMAP cases run the real driver and the encrypted store against scripted TLS connections. They check that an idle poll sends nothing after SELECT, that a deletion and a flag Aether changed itself are found without a scan, that a queued change stays queued, that a list which ends early or is too short deletes nothing, that a flag which changed back after a lost comparison is noticed, that a change reported in the middle of the list deletes nothing, and that a folder with old IDs is scanned once. The random fault test without QRESYNC now compares at every poll. The storage model test also walks the stored messages in windows, and the index test covers the new query.

**Found by reading the diff:** three unknown messages in a row without a text made an empty page that promised more, which the daemon takes for a protocol error. Fixed, with a test.

**Deliberate faults** in a scratch copy each failed a test: accepting a list that is too short, deleting a message named out of turn, not comparing again after one, not counting messages without a text, ignoring the number of messages, forgetting Aether's own change, IDs without padding, a comparison that may stand still, saving the time of the comparison too early, not counting removed messages, giving up after one request for missing texts, comparing at every poll, and never comparing by time.

Not tested: a real server, a large folder over a real connection, and memory use.

T38 • 2026-12-22 • [CONDSTORE and comparisons](../design/uid-comparison.md#condstore-and-comparisons--t38), steps 2 and 3 of ADR-0012 at base 5839d71.

- `nix flake check --cores 2 --no-write-lock-file -L` and `nix build --no-link --cores 2 --no-write-lock-file --print-out-paths --print-build-logs` passed. The configured builder ran 116 tests and built `zvmx2yhdzyxyydl6a01z5p86312hg1gl-aetherd`. The packaged sources, workspace manifest and lockfile matched the working tree.
- In `nix develop --offline --no-write-lock-file`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and `cargo test --workspace --locked --offline` passed. Both runs covered 8 core, 25 storage and 83 daemon tests with one storage measurement ignored. After the temporary trials, the workspace sources were touched to force a local rebuild on the shared external target disk.
- `cargo audit` refreshed the advisory database and found no vulnerabilities in 172 dependencies. The known warning for unmaintained chrono 0.4.46 remains. No change to dependencies, schema or public interfaces.

**Regressions.** The new four-flag test failed on the original changes. The last page returned early with a deleted fifth message still stored. The last page now checks whether the folder needs a comparison. Another test rejects a short listing even if a newer message was removed by EXPUNGE or VANISHED.

**Deliberate faults.** Seven targeted tests passed in a scratch copy before injection. Each of these 14 changes made its test fail individually. Tests use a 100-entry limit for reports and differences, compared with 10,000 in the daemon.

- Accept unconfirmed QRESYNC, reuse a counted cursor with confirmed QRESYNC, omit CHANGEDSINCE, skip counting messages, ignore a count mismatch or stop after the last flags page.
- Skip the daily check, ignore clock reversal, advance a checkpoint before a replacement comparison finishes, lose an oversized report or advance a split report early.
- Count removals of newer messages by EXPUNGE or VANISHED, or ignore VANISHED entirely.

Two early injection attempts were ineffective. One still requested another page and one source replacement missed after an earlier edit. The final run checked that each fault was present and reproduced the old end-of-report behavior.

**Dovecot.** [D36](../research/protocol-trials.md#d36--dovecot-without-qresync) passed with QRESYNC off and CONDSTORE on and off. Hosted providers, large mailboxes and memory use remain untested.

T39 • 2026-12-23 • [Answers the IMAP parser rejects](../design/rejected-answers.md), all steps of ADR-0013 at base 2112bab.

- `nix flake check --cores 2 --no-write-lock-file -L` passed. The configured builder ran 120 tests (8 core, 25 storage, 87 daemon, one storage measurement ignored) and built `niazjyn7d439pl0wph8f49702azk94ah-aetherd`. Its source equals the committed one.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and the same 120 tests passed. The tests were built once and then ran as separate programs in groups. One case was added to a test after that. That test was run again by itself, and the flake check covers the final sources.
- `cargo audit` found no vulnerabilities in 172 packages, only the known chrono warning. No change to dependencies, schema or public interfaces.

**Found by reading the diff:** a stray bracket could end the list of flags too early, and a removed flag would then have counted as confirmed. Flags now count only if a known item or the end follows. This is stricter than the approved proposal.

**Deliberate faults** in a scratch copy each failed a test, 15 in all:

- Reading: a UID that is not certain, an item that comes twice, a header without its length, flags followed by something unknown, brackets that are not counted, a NUL byte in the subject, keeping `\Recent`.
- Using: no stepping over at all, stopping at an odd `* FLAGS`, leaving out a message that cannot be read, a placeholder for an old message, an unreadable entry in a list that does not count, unreadable flags that clear the stored ones, no placeholder for a message that is not sent, and losing the flags of one.

Two were not noticed at first. The case for a header without its length ended in the same error either way. The case for an item that comes twice was covered by the new rule for flags. Both have better cases now.

**Dovecot.** [D38](../research/protocol-trials.md#d38--the-subject-header-against-dovecot) passed with neither extension, with CONDSTORE and with QRESYNC. Dovecot sends nothing that the library rejects, so stepping over was tested only with scripts.

Not tested: a hosted provider, a large mailbox and memory use.

T40 • 2026-12-23 • [The copy a migration keeps](../design/migration-copy.md), all of ADR-0014 at base 9695563.

- `nix flake check --cores 2 --no-write-lock-file -L` passed. The configured builder ran 121 tests (8 core, 26 storage, 87 daemon, one storage measurement ignored) and built `503kbxv7l7jlblv5s21fn6q8dk1zid1d-aetherd`. Its source equals the committed one.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and the same 121 tests passed. The tests were built once and ran as separate programs in two groups.
- `cargo audit` found no vulnerabilities in 172 packages, only the known chrono warning. No change to dependencies or schema.

**Trial with the last v6 version** (cff80f6~1), in a scratch copy with a synthetic profile. v6 queued a message, v7 migrated the profile and recorded the message as sent, and the copy was put back as the [steps](../design/encrypted-storage.md#migration) say. v6 then showed the message as unknown and had nothing to send, until it was released by hand. With the marking left out, v6 would have sent it again.

**Deliberate faults** in a scratch copy each failed a test, 13 in all: no marking, never deleting the copy, deleting it after half the time, keeping one from the future, refusing the unlock if it cannot be deleted, and for a changed password or a removed account: keeping the copy, deleting it too late, ignoring a failed deletion, and deleting it although nothing changed. The fault for a password that is changed before the copy goes was first written wrongly and failed for another reason. It was corrected and run again.

**While testing:** three trees shared one target folder. All were touched before the first build, so Cargo used the v6 library for the newer tree. Each tree has to be touched right before its own build.

Not tested: a crash while the copy is marked, a full disk, and a file system other than btrfs.

T41 • 2026-12-23 • [A real profile with a recovery code](../design/profile-recovery.md), all of ADR-0015 at base ce16225.

- `nix flake check --cores 2 --no-write-lock-file -L` passed. The configured builder ran 123 tests (8 core, 27 storage, 88 daemon, one storage measurement ignored) and built `4v1jfaj4c94j19hng44hcpa9p3wv02c8-aetherd`. Its source equals the committed one.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and the same 123 tests passed. The tests were built once and ran as separate programs in two groups.
- `cargo audit` found no vulnerabilities in 172 packages, only the known chrono warning. No change to dependencies or schema.

**A failed check that was first read as passed.** The first flake check failed: `one_session_holds_every_kind_of_account` still expected the invented accounts in every session. The command around it ended with 0, because its last step was a search in the log. The test now expects only the stored accounts. The checks return their own exit code now.

**Crashes,** by hand with the real program and synthetic profiles: killed at 95 points, 29 during `init`, 35 during `confirm` and 31 during `recover`. After `init` there was no profile, and a new `init` worked. After `confirm` the profile was either confirmed or could be confirmed again. After `recover` exactly one passphrase worked, and the code still did. In the first 55 cases every kill came before the end, so 40 later ones were added, and 20 of those programs had already finished.

**Deliberate faults** in a scratch copy each failed a test, 13 in all: confirming without opening the profile, replacing a confirmed profile, a code that has to be typed in lower case, without spaces or without dashes, no own message for a missing `key.db`, writing the new key before the code is checked, `init` beside a confirmed profile, `init` that keeps the unconfirmed one, printing the code to standard error too, a profile that counts without confirmation, discarding a profile that is in use, and invented accounts in a normal session.

The example in the README was run with the new program.

Not tested: lost power and a full disk.

T42 • 2026-12-23 • [Locking with the desktop session](../design/session-lock.md), all of ADR-0016 at base 943afba.

- `nix flake check --cores 2 --no-write-lock-file -L` passed. The configured builder ran 126 tests (8 core, 27 storage, 91 daemon, one storage measurement ignored) and built `d8an8nd3knkrxhw95xmx9nd7d73d7b4a-aetherd`. Its source equals the committed one.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and the same 126 tests passed. An assertion was added to one test after that. That test was run again by itself, and the flake check covers the final sources.
- `cargo audit` found no vulnerabilities in 174 packages, only the known chrono warning. New are `dbus` 0.9.12 and `libdbus-sys` 0.2.7. No schema change.

The end-to-end tests now start a private bus with an invented logind and never use the bus of the computer.

**On the real system bus,** with a throwaway profile and nothing locked or suspended: logind listed the request to delay sleep, a forged `Lock` sent straight to the daemon did nothing, the listening process did not wake up once in 3 idle seconds, and the request was gone after `aetherd stop`.

**Deliberate faults** in a scratch copy each failed a test, 15 in all:

- Signals: accepting `Lock` or a changed owner of logind's name from anyone, ignoring `Lock`, ignoring a changed owner.
- Sleep: letting the computer sleep before the lock or never, allowing an unlock before the wake-up, no new request to delay sleep after it, refusing every unlock after it.
- Connection: unlocking without logind, staying open when it is lost, counting it as lost without locking, never trying again, taking requests before the first attempt, and a failed listening thread that leaves the daemon running.

The fault for requests before the first attempt was not noticed at first, because the test waited for logind itself. It now checks that there is no control socket before the first answer.

**Real lock and suspend.** The user ran a prepared script with a throwaway profile on 2026-12-23, locked the screen, closed the lid and reported it done. The journal shows the lid at 02:42:13.289 and the suspend at 02:42:13.818. The times at which Aether locked were only on the user's screen and are not recorded.

Not tested: a restart of the real logind.

T43 • 2026-12-23 • [Reading mail for the window](../design/reading-mail.md), steps 1 to 3 of ADR-0018 at base 82bd6f6.

- `nix flake check --builders '' --cores 2 --no-write-lock-file -L` passed on the development laptop, because the configured builder did not answer. It ran 141 tests, and its source equals the committed one.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and 141 tests passed (8 core, 34 storage, 99 daemon, one storage measurement ignored).
- `cargo audit --no-fetch` found no vulnerabilities in 174 packages, only the known chrono warning. No new package, only the feature `event` of rustix. Schema v8.
- `aetherd` read names, dates and mailboxes from a real Stalwart server on this computer ([D39](../research/protocol-trials.md#d39--names-and-dates-from-stalwart-through-mailsock)).

**Deliberate faults** in a scratch copy each failed a test, 18 in all:

- Tables: each of the four triggers that keep `placed` right missing, a scan that ignores a new sender, a migration that keeps the old cursor or leaves changes pending.
- Reading: mail shown before its scan is published, replaced mail shown, a message listed twice.
- Adapters: too long subjects accepted, an unknown mailbox not asked for, mailboxes without names.
- `mail.sock`: nobody told of a change, changes told without a pause, a waiting client that left never noticed, and a lock that leaves the connections or the reader open.

**The write-ahead log mostly stays after a lock.** A first version of the end-to-end test expected it to be gone. It was left behind in 5 of 5 locks at b58f4b0 too, before there was a reader, and in 0 of 5 when the lock waited half a second before it interrupted the storage thread. The interrupts that make a lock fast also stop SQLite from tidying up. The log is encrypted like the profile, and the next unlock uses it.

How long the real code takes to save a page was measured in T44.

T44 • 2026-12-23 • [The first window](../design/user-interface.md#what-is-built), step 2 of ADR-0017 and step 4 of ADR-0018 at base 66c5c62.

- `nix flake check --builders '' --cores 2 --no-write-lock-file -L` passed on the development laptop with 147 tests, because the configured builder did not answer. Its source equals the committed one. The window from that build was run once more as described below.
- In `nix develop`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and 147 tests passed (8 core, 34 storage, 2 ipc, 4 window, 99 daemon, one storage measurement ignored). After the tests, one change made the client wipe the passphrase right after sending it. The flake check covers the final sources.
- `cargo audit --no-fetch` found no vulnerabilities in 217 packages, only the known chrono warning. The 43 new ones are `gtk4` 0.11.5, what it needs, and two of our own. No version of another package changed.
- The end-to-end test of `mail.sock` now uses the client that the window uses, with 300 messages in each account.

**The real window** ran in sway without a screen, with its own D-Bus and an invented profile. Keys came from `wtype` and `wlrctl`, and the accessibility tree and pictures were read after each step. The scripts are not kept.

- No daemon, locked, wrong passphrase, unlocked, moving, opening, scrolling, next and previous message, locked from inside and from outside, and unlocked somewhere else all showed what they should. With a normal keyboard layout every key moved the selection to the expected row.
- The selected message stayed selected while mail of the other account arrived above it.
- The window has only the loopback device and no route. With user namespaces switched off it does not start.
- Other programs of the same user can read neither `/proc/PID/maps` nor `mem` nor `environ`, also after joining the user namespace of the window.

**Found that way,** and not by the unit tests:

- Taking the buffer away from GTK's text view crashed GTK 4.24.1 a moment later, if a screen reader had looked at the window. The view now gets an empty buffer instead.
- Enter was ignored while the window asked for the state, which it does each time it gets the focus.
- A half-typed passphrase stayed in the hidden field when Aether was unlocked somewhere else.

**Measured** on the development laptop, release build:

|What|Result|
|---|---|
|Window on the screen, starts 2 to 5|1.0 to 1.3 s, first start 1.5 to 2.2 s|
|List after that|0.1 to 0.2 s, with 200 as with 24,000 messages|
|300 times `j` in 6.2 s, 24,000 messages|1.6 s of processor time in the window, 0.02 s in the daemon|
|5 s without input|no processor time and no wake-ups|
|Memory (RSS)|107 to 119 MB, of which 28 to 36 MB are its own|
|`aetherd lock` with a window open|12 to 24 ms|
|Saving invented mail of two accounts|70 to 77 ms for 125 messages, the same for 10,000 as for 100,000|

Another run showed 0.3 s of processor time in the 5 s without input. It does not count, because a mistake in the script made it begin while the window was still starting.

**Saving with the tables of schema v8:** `page_and_publish_commit_time` at 82bd6f6 and at 66c5c62, in alternating order. In the runs that can be compared, half of the pages with 125 messages of 8 KiB took up to 430 to 443 ms instead of 408 ms, and with 50 messages 129 to 130 instead of 113 ms. Other activity on the laptop changed the numbers by up to a factor of two.

T45 • 2026-12-23 • [Marking mail as read and starring it](../design/changing-mail.md#built), ADR-0019 at base 9c312d5.

- `nix flake check --builders '' --cores 2 --no-write-lock-file -L` passed on the development laptop with 153 tests, because the configured builder did not answer. Its source equals the committed one.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and 153 tests passed (8 core, 37 storage, 2 ipc, 4 window, 102 daemon, one storage measurement ignored).
- `cargo audit --no-fetch` found no vulnerabilities in 217 packages, only the known chrono warning. No new package, only the feature `v4_14` of gtk4. The schema is still v8.
- Changes arrived at a local Dovecot and a local Stalwart and were compared with a second client ([D40](../research/protocol-trials.md#d40--changed-flags-at-dovecot-and-stalwart-through-mailsock)).

**The real window** ran in sway without a screen, as in T44. Starring, taking the star back, read and unread, opening, the refused change and hiding its notice showed what they should, in the list and in an open message. Everything was still there after a lock. A listener on the accessibility bus heard every key's effect and the refusal. At first the star was cut off to "…", because its column was too narrow. The pictures showed that, no test did.

**Two mistakes found by reading, both fixed.** Three checks were over within seconds when the network was gone, so a change would have been given up for that. And the window changed whatever message had the number of the selected row at that moment, which can be another one if the first is gone.

**Measured** on the development laptop with 5,000 invented messages per account, on `mail.sock`:

|What|Time|
|---|---|
|One change now and then, until it is stored|half within 4.8 ms, slowest of 15 7 ms|
|985 changes in a row|3.8 s, half within 3.7 ms each, slowest 22 ms|
|50 rows, nothing waits|half within 0.7 ms|
|50 rows during those 985 changes|half within 2.0 ms, slowest of 50 3 ms|

**Deliberate faults** in a scratch copy each failed a test, 23 in all:

- Queue: replaced wishes that stay, a sent change that is deleted, a change without effect that is queued, what was sent left out of the comparison, and a refused change that counts as confirmed.
- New scan: a change that can be sent during it, one that stays held after it, one that keeps its old generation, and one that is sent for a message that is gone.
- Showing: held or sent changes left out, the wrong order, a confirmed flag that is not stored, and a dismissal that forgets newer refusals.
- Sending: an unconfirmed change that blocks for good, checks that go on without an answer, nothing or the wrong account woken, no wait for more changes, and a visit to every folder.
- `mail.sock`: any flag accepted, a lost message reported as stored, and an invented server that refuses nothing.

A change that can be sent during a new scan was not noticed at first, because an older one was always in front of it. The test now covers a scan that starts with an empty queue.

Not covered by a test: the window's keys and its check that the message is still the same one.

T46 • 2026-12-23 • [Archiving and deleting](../design/moving-mail.md#built), ADR-0020 at base ddf6b7a.

- `nix flake check --builders '' --cores 2 --no-write-lock-file -L` passed on the development laptop with 166 tests. Its source equals the committed one.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and 166 tests passed (8 core, 41 storage, 2 ipc, 5 window, 110 daemon, one storage measurement ignored).
- `cargo audit --no-fetch` found no vulnerabilities, only the known chrono warning. No new package and no new feature. The schema is still v8.
- Moves arrived at a local Dovecot and a local Stalwart, also after connections that broke right after the command was sent ([D42](../research/protocol-trials.md#d42--moves-at-dovecot-and-stalwart-through-mailsock)).

**The real window** ran in sway without a screen, as in T44, at full and at half width. Archiving, deleting, several at once, undo in reverse order, undo when it was too late, a refused move that brings the message back, deleting from an open message, emptying the inbox, keys on the empty inbox and a lock showed what they should. The accessibility bus reported every effect. At half width the keys for scrolling and locking are cut off in the bottom line.

**Two things that only the pictures showed,** both fixed: the sentence about undo was as dim as the keys it replaces, and an inbox that was just emptied said "No mail yet".

**Two wrong assumptions on the way:**

- The first draft of the proposal said that moving twice is harmless. A race against Dovecot made two copies of every message ([D41](../research/protocol-trials.md#d41--moving-mail)). That is why a move is never sent again by itself.
- A test expected every invented mailbox to be an inbox. The invented accounts have a trash now.

**Deliberate faults** in a scratch copy each failed a test, 39 in all: 14 in the queue and what lists leave out, 6 in the waiting and in finding the folders, 11 in the IMAP adapter, 5 in the JMAP adapter, 2 in `mail.sock` and 1 in the window's selection.

Not covered by a test: the window's keys, and a server that takes long to answer a move.

T47 and T48 • 2026-12-23 • [Choosing a mailbox, back from the trash, and deleting for good](../design/deleting-for-good.md#built), ADR-0021 at base f5d34ce.

- `nix flake check --builders '' --cores 2 --no-write-lock-file -L` passed on the development laptop with 172 tests. Its source equals the committed one.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and 172 tests passed (8 core, 41 storage, 2 ipc, 6 window, 115 daemon, one storage measurement ignored).
- `cargo audit --no-fetch` found no vulnerabilities, only the known chrono warning. No new package and no new feature. The schema is still v8.
- Both steps worked at a local Dovecot and a local Stalwart ([D43](../research/protocol-trials.md#d43--back-from-the-trash-at-dovecot-and-stalwart), [D44](../research/protocol-trials.md#d44--deleting-for-good-at-dovecot-and-stalwart)). The connection to Dovecot was also cut after each command of a deletion.

**The real window** ran in sway without a screen, as in T44. At full width: the list of mailboxes, an empty trash, a deleted message that appears in the trash, back to the inbox, undo, the archive, and a lock that clears the names. At full and at half width: deleting for good from the list and from an open message, undo, undo when it was too late, and the trash after a lock. At half width the bottom line cut off the two keys that only the trash has. They come right after `M mailboxes` now.

**Mistakes on the way:**

- The first version of the move rules counted the trash as a mailbox that a message leaves when it goes there. A test found it.
- A test used `inbox` as an example of a target that is refused. It is allowed now, so the example is `sent`.
- The note about freed space in the profile first said that old pages stay. `secure_delete` overwrites them, and a test checks that it is on.

**Deliberate faults** in a scratch copy, 38 in all. 37 failed a test:

- 18 for the first step: 7 in the rules of a move and what lists leave out, 2 in the sync task, 3 in JMAP, 3 in the names of IMAP folders, 3 in the window.
- 19 for deleting: 4 in the rules, 6 in JMAP, 7 in IMAP, 1 in `mail.sock` and 1 in the client.
- **Not noticed:** leaving out the check that a message is in any mailbox at all. It has no effect, because the storage gives every message a mailbox. It stays, because the rule behind it would be true for none.

Not covered by a test: the window's keys and sentences, and a message that is marked but whose removal is never confirmed at a real server.

T49 • 2026-12-23 • The way back also from the archive, [addition to ADR-0021](../decisions/ADR-0021-deleting-for-good.md#addition--2026-12-23) at base 1059191.

- `nix flake check --builders '' --cores 2 --no-write-lock-file -L` passed on the development laptop with 172 tests. Its source equals the committed one.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and 172 tests passed. The tests for the way back cover the archive too. `Cargo.lock` is unchanged, so the audit of T48 still holds.
- It worked at a local Dovecot and a local Stalwart ([D43](../research/protocol-trials.md#d43--back-from-the-trash-at-dovecot-and-stalwart)), and in the real window: `i` in the archive, undo, and nothing in the inbox.
- 4 deliberate faults each failed a test: no way back from the archive, one from every label, one that leaves the message in the archive with JMAP, and two commands on one key.

T50 • 2026-12-23 • [Sender, subject and time of IMAP mail](../design/message-text.md#order-of-work), step 1 of ADR-0022 at base c11cb76.

- `nix flake check --builders '' --cores 2 --no-write-lock-file -L` passed on the development laptop with 175 tests. Its source equals the committed one.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and 175 tests passed.
- `cargo audit --no-fetch` found no vulnerabilities, only the known chrono warning. **7 new packages:** `mail-parser` 1.0.6, `encodify` 1.0.3, `encoding_rs` 0.8.44, `hashify` 0.3.2, `core_detect` 1.0.0, `multiversion_no_op` 1.0.0 and `scopeguard` 1.2.0. The [notices of mail-parser](https://github.com/stalwartlabs/mail-parser/security/advisories) were read on this day: two, both fixed in this version.
- A local Dovecot 2.4.5 with seven odd messages: encoded and unencoded names, Japanese, 900 senders, a subject of 15 kB, no names at all and a broken address. All were listed in the order of the server's time, with readable names. An address that cannot be read is left out.

**What changed for existing mail:** two spaces in a folded subject become one, and signs that have no place in a list, such as NUL or a line break, become a space. Mail that is stored already gets its sender and time with schema v9.

Not covered: a server that writes `INTERNALDATE` wrongly, except scripted, and any hosted provider.

T51 • 2026-12-23 • [Schema v9: a place for fetched texts](../design/message-text.md#5-the-profile), step 2 of ADR-0022 at base 3f25e5e.

- `nix flake check --builders '' --cores 2 --no-write-lock-file -L` passed on the development laptop with 178 tests. Its source equals the committed one.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and 178 tests passed. No new package.
- 18 planted faults were all noticed, among them a text that is lost in a scan, HTML that is never deleted, words of a removed account that stay in the search index, and a copy that would still delete mail.
- **A real upgrade:** the program of 3f25e5e synced seven messages from a local Dovecot 2.4.5, and the user starred one and moved one to the trash while the server was off. The new program kept the old profile as `profile.v8.db`, fetched the mail again, and sent both changes 31 seconds after the first sync. The old program refused the new profile. Started on the copy, it showed the mail again and gave up the move that had waited in it. The server stayed as it was.

**Measured** in a release build on the laptop's own disk, once, with 100,125 invented messages:

|Step|Median|Slowest|
|---|---|---|
|Find the newest message without a text, among 125|0.05 ms|0.17 ms|
|The same among 100,000|0.04 ms|0.08 ms|
|Keep 4 KiB of text and 20 KiB of HTML|6 ms|47 ms|
|Keep 32 KiB of text and 224 KiB of HTML|17 ms|139 ms|
|Keep 256 KiB of text|129 ms|443 ms|

Removing 25 messages in one turn takes 3 ms without texts, and about 2 s if each has 256 KiB of text. Changes of the user wait that long, a list and a lock do not. So much plain text in many messages is rare. If it shows with real mail, the turns have to count bytes.

**Decided while building:** in the copy of the old profile, moves and deletions that wait are given up. ADR-0014 did not speak about them, because v6 and v7 had none.

Not covered: the upgrade of a large profile, and how much a profile grows with real mail.

T52 • 2026-12-23 • [Fetching and reading texts](../design/message-text.md#fetching-in-detail), step 3 of ADR-0022 at base 6e71dc7.

- `nix flake check` passed on the same source, with 186 tests.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and 186 tests passed. No new package.
- 18 of 19 planted faults were noticed. The other one tells the window about every fetched text. That only costs time, and step 4 changes that place and gets a test for it.
- **Local Dovecot 2.4.5,** 1,007 messages, with a program in between that hung up right after the first three requests for texts: all texts were there 5.9 seconds after the first sync, 136 requests, 1,067 KiB received. Nothing was marked as read. Among them were text with HTML and a 2 MiB attachment, the same attachment before the text, only HTML, Japanese, a broken structure, an empty message and 780 kB of plain text.
- **Local Stalwart 0.15.5** over JMAP: the texts of the three messages in the inbox.

**Changed after the first trial:** a message was given up for the session after two failures. Two dropped connections in a row did that to a good message, so it is four now.

**What did not become readable:** a text behind an attachment of more than 256 KiB, and the message with the broken structure. Both show an empty text.

Not covered: a slow or metered connection, a mailbox with many large attachments ([limit](../design/message-text.md#fetching-in-detail)), and any hosted provider.

T53 • 2026-12-23 • [An opened message](../design/message-text.md#an-opened-message), step 4 of ADR-0022 at base f6e13b7.

- `nix flake check` passed on the same source, with 188 tests.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and 188 tests passed. No new package.
- 19 of 19 planted faults were noticed. One of them, a `fetch` that does nothing, only after a test for it was added.
- **The real window** on an invisible screen, with local Dovecot 2.4.5 and a program in between that held back the requests for texts: "not here yet" until the text arrived, a text of 0.7 MB that was cut off and then whole while the window stayed at line 33, one of 2 MB that stays cut off, a damaged and an empty message, a large attachment without a size, and a file name with a hidden sign that turns the direction, which showed its real ending. A screen reader was told that the text arrived.

**Corrected from step 3:** every IMAP message above 256 KiB counted as cut off, also if only an attachment was. The window would have said that above most texts with a large attachment. Now it depends on the part in which the end is missing.

**A mistake of the trial:** the program in between closed every connection that was silent for 5 seconds. That looked as if a request for many messages failed. Answers of 2 MiB arrive in one piece.

Not covered: the window with JMAP, a slow connection, and any hosted provider.

T54 • 2026-12-23 • [Damaged mail and broken connections](../design/message-text.md), step 5 of ADR-0022 at base 8b58df1.

- `nix flake check` passed with 188 tests. The source it built is the same as the committed one.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and 188 tests passed. No new package.
- 4 of 4 planted faults were noticed.
- **300 randomly damaged messages** (flipped, missing and repeated bytes, NUL, broken boundaries, lines of 70,000 letters) and one good one in local Dovecot 2.4.5, and the about 200 of them below 100 kB in local Stalwart 0.15.5. A program in between passed the bytes on without decrypting them, and hung up 20 times at random places.
- **Result of three random seeds:** every message was listed on both servers (301 of 301, and 194, 202 and 203). Over JMAP all had their text. Over IMAP 1 or 2 were given up after four failures, and all of those came when they were opened. With a good connection none was missing. In one of the runs a message was marked as not readable. Nothing was marked as read, no control character was left in what `mail.sock` answers, and the daemon used at most 42 MB.
- **Eight short runs** that broke JMAP more often: it was in sync at the end of each, and one of its texts was given up.

**Two faults found and corrected:**

- **A JMAP message without a preview stopped its account.** Stalwart leaves the preview out if a message has no text, and the adapter took that for a protocol error. An older build listed 0 of 50 messages, the corrected one all 50. One mail with nothing but an attachment is enough.
- **Senders and subjects over JMAP kept control characters,** such as a line break in an encoded name. They become spaces now, as over IMAP.

**Mistakes of the trial:** the first version of the program in between decrypted the traffic. Aether refused it at first, because the server named an address other than the configured one. Later one JMAP connection got no answer and held the account until the trial ended. That did not happen in 11 runs without decryption, so the trial is the likely cause, but this is not proven.

Not covered: a server that stays silent ([limit](../design/provider-interface.md#still-open)), mail that is damaged in ways only real senders manage, and any hosted provider.

T55 • 2026-12-24 • [HTML mail](../design/user-interface.md#html-mail) in WebKitGTK (ADR-0017), at base 23eb044.

- `nix flake check` passed with 188 tests. The source it built is the same as the committed one.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` and 188 tests (the new cases went into existing ones) passed. Seven new packages, all bindings: webkit6, javascriptcore6, soup3, their `-sys` packages and a second system-deps. No other package changed. `cargo audit` found no vulnerability, and only the known warning about chrono.
- 6 of 6 planted faults in storage, daemon and protocol were noticed. **The window has no automatic test.** Its barriers were taken away one at a time in copies instead ([G4](../research/gui-frameworks.md#g4--html-mail-in-the-real-window--2026-12-24)).
- **The real window with local Dovecot 2.4.5:** a newsletter with 45 kinds of remote addresses, a link, damaged HTML, HTML from 200 days ago that had to be fetched again, paging quickly, WebKit killed, a lock while it starts, links inside the mail and out of it, and mail that needs too much memory. Nothing was asked for, and no WebKit process stayed after a lock.

**Found by the trial and corrected:**

- **Name lookups left the window** although it has no network.
- **A mail took the keyboard** with a field that takes the focus by itself.
- **Smooth scrolling lost keys,** and one step was twice as far as intended.
- **A mail of 1 MB filled 1.8 GB,** and one of 5 kB never finished.

**Mistakes of the trial:** at first WebKit crashed in every mode, because the script passed on rights that its sandbox refuses, and all counts were zero. The next counts were too low, because the fake name service gave no proper answer. One comparison ran before the mail was open. None of these counts was used.

Open: [WebKitGTK is too old for real mail](../design/connections.md#still-open-before-a-real-account).

T56 • 2026-12-24 • WebKitGTK 2.54.5 and WebKit's end at a lock, at base 5dc3c77.

- **The version.** `flake.nix` compiles 2.54.5, because the pinned nixpkgs has 2.54.3. Its hash is the one that webkitgtk.org publishes. The window and WebKit's own processes were seen to run from this build. All seven faults of [WSA-2026-0008](https://webkitgtk.org/security/WSA-2026-0008.html), the newest advisory, are corrected before 2.54.5.
- `nix flake check` passed with 188 tests. The source it built is the same as the committed one.
- In `nix develop`, all 188 tests passed before the window was corrected. After that fmt, clippy and the window's 7 tests passed again there. `cargo audit` found no vulnerability, and only the known warning about chrono.
- **The trials of T55 with the real window** were repeated on the corrected build: remote addresses, links inside the mail and out of it, damaged and old HTML, quick paging, WebKit killed, a lock while it starts, and mail that needs too much memory. Nothing was asked for. The barriers were compared again too ([G4](../research/gui-frameworks.md#g4--html-mail-in-the-real-window--2026-12-24)).

**Found by the trial and corrected:** WebKit stayed for up to 5 seconds after a lock, with the mail in its memory. The timer that ends a mail which never finishes also kept WebKit alive. It was measured at 3.8 s, and came from the window's own code, not from the new version. Now all processes were gone 0.15 to 0.53 s after the lock, in seven cases.

**Mistakes of the trial:** the first correction covered only the first mail after an unlock, which the crash trial showed. In one run most scripts did not start and the old logs were read. It was repeated with new logs that name the program they tested.

Not covered: the mouse, and 2.54.6. That one appeared on the server on 2026-12-23. Its notes name several crashes, and no advisory.

T57 • 2026-12-24 • [Saving attachments](../design/saving-attachments.md#built) (ADR-0023), at base 17e74ab.

- `nix flake check` passed with 201 tests, one ignored as before. The derivation it built is the one of the committed code. In `nix develop`, fmt, clippy and the same 201 tests passed. `cargo audit` found no vulnerability, and only the known warning about chrono. No package was added.
- **Real servers:** [D48](../research/protocol-trials.md#d48--saving-attachments-at-dovecot-and-stalwart), Dovecot and Stalwart on loopback, with broken connections.
- **The real window** on an invisible screen with the invented accounts and an invented home folder: one file, all files, a second file with the same name, a file called `../../.profile`, 20 MB while reading went on in other pages, `x`, a lock and closing the window in the middle. The contents were right, all files had mode 0600, and no unfinished file was left. A screen reader gets the list, "Saving" and the result.

**Found on the way and corrected:**

- **Pictures between the texts were missing in the list,** in both adapters and since T52. A phone's mail with photos named none of them.
- **Closing the window while it saved** went on until the file was complete, because the window's end was noticed too late. Now it ends within about 0.1 s.
- **The progress was hidden** for some seconds behind an older sentence.
- **An empty answer for a part of unknown length** looked like a complete file. Now it is called damaged.

**Mistakes of the trial:** zsh did not overwrite an old log and an old script, which looked like a new result twice. The first letter that was opened had no attachments.

Not covered: Fastmail, any hosted provider, a real network, a full disk, a download folder on NFS, Orca itself and the mouse.

T58 • 2026-12-24 • [The mouse](../design/user-interface.md#the-mouse), at base 12767c2.

- In `nix develop`, fmt, clippy for the window and all 202 tests passed, one ignored as before. `nix flake check` passed with the same tests, and the derivation it built is the one of the committed code. No package was added, so `cargo audit` was not repeated.
- **The real window** on an invisible screen with the invented accounts, driven by an invented mouse. The keyboard only typed the passphrase. Starring by button and in the column, opening, next, back, mailboxes, trash, archive, undo, attachments, save, stop, lock and unlock did what they say. A stopped download left no file.
- **Double-clicks** on "Mailboxes", on a mailbox, on a message and on "Archive" each did one thing, and the message that came below the pointer stayed unread.
- **At 480 pixels** the buttons take two lines and all can be reached. Tab stops once at each.

**Found on the way and corrected:** the first version put the buttons in one line that the wheel should move. It did not move, so "Lock" could not be reached in a narrow window. "Stop" stood in the middle and moved the button beside it.

**Mistakes of the trial:** a mouse that was plugged in for each click alone did not click. The position of "Unlock" from the accessibility bus was wrong, which looked like a dead button. The script listed only three of the buttons.

Not covered: a real mouse, a touchpad, Orca, and the Gmail account.

T59 • 2026-12-24 • [Accounts in the window](../design/accounts-in-the-window.md) (ADR-0025), at base 68c996d.

- In `nix develop`, fmt, clippy for the whole workspace and all tests passed. The tests ran in parts, and the four about changing accounts again after the last change to the daemon. `cargo audit` found no vulnerability, and only the known warning about chrono. No package was added.
- `nix flake check` passed in 20 minutes with 209 tests, one ignored as before. The derivation it built is the one of the committed code.
- **With the real daemon:** a server is contacted right after its account is added. A wrong passphrase or an invalid host ends no connection. A locked Aether refuses both commands.
- **The real window** on an invisible screen with a local Dovecot and a local Stalwart: a refused login in words, then the right password, JMAP, the same address twice, two accounts in one list, removing one of them, and all of it with an invented mouse and keyboard. At 480 pixels the form fits.
- **Locks:** Ctrl+L empties a form that was filled in. A lock 0.05, 0.3, 0.6, 0.9 and 1.3 s after "Add" always left Aether locked, and the window said correctly whether the account was added. In a unit test a lock interrupted the removal of 500 messages, and all of them were still there.

**Found on the way and corrected:**

- **A large mailbox looked like a login that hangs,** because the state stayed `starting` until everything was here. There is a new state for it, `fetching`.
- **The form was cut off** in a narrow window, because of one long label.

**Mistakes of the trial:** zsh did not overwrite an old script, so one run repeated the old steps. The position of the radio buttons from the accessibility bus was wrong, so JMAP was not chosen at first.

Not covered: a hosted provider, a token (only that the form offers it), how long removing a large account takes with the texts of schema v9 (32 s for 10,000 messages before that, T31), Orca itself, and a real mouse.

T60 • 2026-12-24 • [Writing mail](../design/writing-mail.md) (ADR-0026), steps 1 to 5, at base 63c5ede.

- In `nix develop`, fmt, clippy for the whole workspace and all tests passed after every step. At the end these were 234 tests, one more ignored as before. `cargo audit` found no vulnerability, and only the known warning about chrono. Three packages came with the message builder, as approved.
- `nix flake check` passed in 21 minutes with the same tests. The derivation it built is the one of the committed code (1cf79ea).
- **The real window** on an invisible screen with a local Dovecot and an invented SMTP server: a draft that is kept, opened, thrown away and brought back, a mail taken back within 10 seconds, one that is sent once with one copy in Sent, a reply to all with the right headers, recipients that are refused, put off or unclear, and the warnings before a second try. A lock while typing and a closed window lost nothing. At 480 pixels the page fits.
- **Files:** equal checksums for attached and forwarded ones. A pipe, 40 MB, a lock in the middle of a file and "Stop" were handled as described. Two files dragged in worked with an invented mouse.
- **JMAP** from the window with a local Stalwart: a mail with a file reached the other account whole, and the page of the account has no switch for the copy.
- **While things break** ([D51](../research/protocol-trials.md#d51--sending-while-things-break)): 58 broken connections, killed daemons and locks. Nothing arrived twice, and what is unclear is shown as that.
- **The step from v9 to v10** with the real old and new programs kept all texts ([D51](../research/protocol-trials.md#d51--sending-while-things-break)).

**Found on the way and corrected:**

- **A mail that everybody has** could be made a draft again, with nobody to send it to.
- **A lost connection hid the reason.** If the question did not get out, "broken pipe" replaced the daemon's "locked".
- **A refusal by Stalwart** was shown as unclear, and its copy in Sent as unread.
- **"Stop"** did not count while the window was still connecting.
- **The outbox claimed that there is no copy** in Sent. If only the last answer was lost, there may be one, so it now says that Aether could not put one there.

**Mistakes of the trial:** zsh did not overwrite an old script again. `wtype -k G` sends `g`. A script expected new mail within 10 seconds, but Aether looks every 30. Stalwart does not deliver to the sender's own address if the copy in Sent has the same ID, which looked like lost mail. The comparison of texts before the upgrade began before the old program had all of them.

Not covered: a hosted provider, a power failure, a full disk, Orca itself, a real mouse, and input methods for Japanese or Chinese.

T61 • 2026-12-25 • [New mail without the wait](../design/new-mail.md) (ADR-0027), steps 1 to 4, at base 31f11b7. In a cloud container with the tools of the pinned nixpkgs, **without the window** and without `nix develop`, because that would compile WebKit.

- fmt and clippy passed for each of the three commits, clippy without the window crate. `cargo audit` found no vulnerability, and only the known warning about chrono. No package was added.
- **Tests:** 12 are new. In the last full run 228 of 231 passed, one more was ignored as before, and three failed. Those three fail as often without this work, see below.
- **11 breaks made on purpose** in copies of the code. Two of them were not noticed at first: the limit for the size of an event, and silence on a stream that is already open. Both tests were made stricter, and then all were caught.
- **Real servers:** [D52](../research/protocol-trials.md#d52--new-mail-over-idle-and-the-event-source). New mail shows after 1.5 s over IMAP and 1.0 s over JMAP.

**Three tests that depend on timing.** Repeated with several at once on 4 cores, the program before and now:

|Test|Before|Now|Why|
|---|---|---|---|
|`a_file_takes_turns_with_changes_and_texts`|18 of 40 failed|17 of 40|It wants a text between two pieces of a file. If the next question for a piece is quick enough, there is none. Not looked into further|
|`a_queued_change_wakes_the_task_and_survives_a_new_scan`|2 of 40|3 of 40|A change that waits during a full scan goes out with the next round, [up to 30 seconds later](../design/provider-interface.md#writes). The test wakes the task three times, which usually starts that round at once. With a single wake-up the old program failed 5 of 5|
|`a_move_waits_until_it_may_be_sent`|2 of 15|1 of 15|The time is stored in whole milliseconds, rounded up. A quick look then finds up to 1 ms more than the limit of the test|

They were left as they are, because they are not part of this.

**Mistakes on the way:** tests as root fail where the daemon hides something from others. The first copies for the breaks shared one build folder, because the Nix shell sets a variable called `name`. One break had a typing error and counted as caught.

Not covered: `nix flake check`, the window with this daemon, and any hosted provider.

T62 • 2026-12-25 • The checks of [new mail without the wait](../design/new-mail.md) that the cloud session could not do, on the laptop.

- `nix flake check` passed in 18 minutes: 246 tests, one more ignored as before. It ran at a7b58f9, whose files are the same as those of 4b1f6ba. The three tests that depend on timing (T61) passed.
- **The real window** on an invisible screen, with the package from that check. IMAP with a local Dovecot 2.4.5 and a second client, JMAP with a local Stalwart 0.15.5 and mail that another account sent. One run each:

|What|IMAP|JMAP|
|---|---|---|
|New mail while the list is open|1.58 s|1.17 and 1.06 s|
|A star of the other client|1.60 s|1.05 s|
|Removed by the other client|1.60 s|1.08 s|
|New mail after 34 quiet seconds|1.56 s|1.15 s|
|New mail after a star of the user|not tried|1.19 s|
|Mail that came while locked, counted from the unlock|0.71 s|0.83 s|

- The chosen line stayed on its message when a new one came above it. An open message stayed open. A mail that came while typing changed nothing in the draft.
- **A probe of Stalwart without Aether,** one run: `Email/import` caused no event within 4 seconds, twice, and `Email/set` did at once. Mail that Stalwart delivers does cause one, as the table shows. So what another program imports over JMAP may take up to 30 seconds.

**Mistake of the trial:** the first JMAP run took 23 to 30 seconds for everything. The proxy of the trials waited for the end of each answer, and the event stream has none. It passes the stream on now. That run shows what a user behind such a proxy gets: no error, and mail as late as before.

Not covered: a hosted provider, a real screen, Orca itself, and a laptop that slept.

T63 • 2026-12-26 • Sending, flags, files, moves and deleting at [Gmail](../decisions/ADR-0024-first-hosted-account.md), with mails that the trial sent itself ([D53](../research/protocol-trials.md#d53--changes-and-sending-at-gmail)). Everything worked but the files of a long mail, which is corrected in 46606c7 and then worked there too.

- fmt, clippy and all 247 tests passed with the correction, one more ignored as before. The new test has Gmail's refusal, one that only holds for now, and a refused piece of a listed file.
- `nix flake check` passed at 46606c7 in 18 minutes. The Gmail trial has that build now.

**Mistakes of the trial:** its first way of cleaning up trusted the lists right after asking, but Aether hides a mail 10 seconds before the server hears of the move. It also forgot that the copy in Sent is a mail of its own at Dovecot. Both showed in the rehearsal and not at Gmail. zsh did not overwrite an old log again.

T64 • 2026-12-26 • The [new look](../design/user-interface.md#the-look) of the window, sorting and the entry for the launcher ([ADR-0028](../decisions/ADR-0028-look-and-order.md)), with invented mail and a local Dovecot on an invisible screen.

- fmt, clippy and all 249 tests passed, one more ignored as before, and `nix flake check` passed in 19 minutes. Two are new: sorting through `mail.sock`, and mail that keeps its place with unread first. The one for the order in the profile covers sorting too.
- **Every page was looked at** at 1366 pixels, and the list, the mailboxes and an open mail at 683 and 455 too. The icons were those of Papirus and Adwaita, and on the pages for writing there were none, so the buttons had words.
- **Writing at a local server** went as before: kept, opened again, thrown away and back, sent and taken back, sent, and one copy each in Sent.
- **The mouse alone** opened mailboxes, sorted, archived, took back, locked and unlocked.
- **fuzzel** showed the entry with its icon, also for "mail".
- **100,000 messages,** three runs each: newest first 77 to 109 ms and 42 to 51 ms for the two answers, every other order 417 to 516 ms each. The daemon used at most 85 MB.

**Faults of the first version,** found in this way and corrected: `G` in the mailboxes led to the first one, because headings were counted. After `?` was closed all keys went to the mailboxes. After a mail was taken back the line still said that it is sent in 10 seconds.

**Mistakes of the trial:** two runs looked at old pictures, because zsh did not overwrite a log and the run never started. `wtype` sends a capital letter without Shift, so `Shift+S` seemed broken. The trials now hold Shift.

The user then opened it on the real screen with the Gmail account and said that it works. Not covered: Orca itself.

T65 • 2026-12-26 • What the user met when adding a second Gmail account in the [new window](../design/user-interface.md#the-look): a list at the side that was too long, and a form that did not say which passphrase it wants.

- **Accounts fold** at the side, one is open at most. The user chose this over hiding the folders of Gmail and over one list for all accounts.
- **The form** fills in the servers of Gmail, asks for "Your Aether passphrase (the one you unlock with)", and says "that is not your Aether passphrase" instead of "wrong passphrase or damaged profile". The user had taken that for a bug. A passphrase with every printable sign worked in the form and on the start page, so no key is lost there.
- fmt, clippy and all 250 tests passed, one of them new, one more ignored as before. `nix flake check` passed in 19 minutes.
- Tried on the invisible screen with two invented accounts, by keys and by mouse, with one real one at a local Dovecot, and the form without a network.

**Mistake of the trial:** two runs failed because `nix flake check` was compiling at the same time. The trials type at a fixed speed, so nothing else may run beside them. They passed afterwards with the package that the check had built.

Two Gmail accounts sync beside each other in one profile, as the accounts page of the user shows.

UI preview • 2026-12-26 • [Standalone mockups](../design/mail-preview.html)

- Ran the existing T65 window with isolated XDG directories, headless Sway and `aetherd serve --synthetic 50`. Expanding an account left All inboxes open. At 455 pixels the 200-pixel sender column left only a few letters of the subject.
- Ran `node .cargo/preview/check.mjs` (local review helper) against the file in headless Chromium 159 at 1366, 683 and 455 × 768. Checked inbox widths, opening a message, reply, switching accounts by button and simulated shortcut, focus, preserving the last account's folders and keeping shortcuts out of the composer. Fixed a misplaced sender in the narrow single-account view and verified its position after the fix.
- The desktop portal and D-Bus reported warnings in isolated runs. Desktop integration, physical shortcuts and accessibility tools remain untested. No native code changed. No Cargo or Nix builds, audit or live mail trials.

T66 • 2026-12-26 • [Native GTK redesign](../design/user-interface.md#the-look) and [optional mail metadata](../design/ipc.md#mailsock)

- In `nix develop`, the first `cargo test --workspace --locked` exposed an extra null field in a legacy response in `reading::tests::questions_are_answered_and_nonsense_is_refused`. Made both fields opt-in and kept the original JSON assertions. The focused rerun passed. Coverage includes pending flag edits, pagination through a hidden page, attachment presence, account selection, folder visibility and local dates.
- Passed `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo build --workspace --locked`, `cargo test -p aether-window --locked` and `cargo audit`. The audit still warns about unmaintained chrono 0.4.46 (RUSTSEC-2026-0543). Passed `nix flake check -L` including the full frozen workspace tests (251 passed, one measurement ignored), release build and lint checks. Passed `nix build --no-link --print-out-paths`.
- Used an isolated D-Bus session, headless Sway, private XDG directories and `aetherd serve --synthetic 50` without sync. Tested at 1366, 683 and 455 × 768. A virtual pointer click took All inboxes (66 unread) directly to account two (33 unread). Checked Ctrl+0/1/2, reader, starring, menu, draft save, Ctrl+1 staying in the composer, and locking. The release window also switched accounts with a T65 daemon and omitted unavailable metadata. Synthetic release screenshots are local under `.cargo/preview/native/`.
- Checked the trial launcher with `bash -n` and verified the T66 package link and T65 rollback link. Left the running daemon alone. Portal warnings occurred in the isolated session. No live Gmail, physical dwl keys, Orca or large mailbox measurements.

T67 • 2026-12-26 • First tile on dwl

- Reproduced the clipped passphrase field on the installed dwl 0.9 with a private headless output, D-Bus session and XDG directories. Used `WLR_BACKENDS=headless`, `WLR_RENDERER=pixman`, `GSK_RENDERER=cairo`, `wlr-randr --output HEADLESS-1 --custom-mode 1366x738` and a locked synthetic profile. T66 had been checked on Sway after opening the inbox and locking again. That missed the first map.
- T66 advertised a 3055 px minimum width before the status reply, while the sidebar and all toolbar actions participated in layout. dwl configured a 3055 × 734 tile and kept it even after GTK lowered the minimum to 360. The floating toggle caused another layout. In [open](../../crates/window/src/window.rs), applying the existing start page before presentation now hides those controls before GTK measures them.
- Passed `nix develop` with `cargo fmt --all -- --check`, `cargo build -p aether-window --locked`, `cargo test -p aether-window --locked` (16 passed) and `cargo clippy --workspace --all-targets --locked -- -D warnings`. Checked first map with the daemon locked, already unlocked and absent. Filtered synthetic Wayland events for geometry and checked screenshots. Asserted the initial minimum fits a 451 px tile, final geometry equals the output less the two 2 px borders per axis, and no GTK critical occurred. Saw a 360 px initial minimum and 1362 × 734 final size. At 455 × 738 the locked page also centred correctly at 451 × 734. The private session lacks working desktop portals.
- The first Nix run ended with SIGTERM during compilation. The retry passed `nix flake check -L` (251 tests passed and one measurement ignored) and `nix build --no-link --print-out-paths`. Repeated the locked checks at both widths with the packaged window. Verified the trial launcher now points to T67 and retained T66. No live Gmail session or desktop changes. The T66 audit was not repeated for this window-only change.

### T68 • Daily-use follow-up: spam placement and message images

2026-12-27 • Packaged T67 on the development laptop. The user reported one short plain-text send without attachments that Gmail received in Spam, with a generic automatic detection reason. No private message or header was inspected.

- In a private network namespace, queued three synthetic plain-text messages through `mail.sock`, including a short sample matching the shape of the user's test. The existing `writing/smtp.py` TLS peer accepted each once. The ASCII and Unicode samples parsed without reported defects, used CRLF, and had the expected sender, recipient, date, Message-ID and decoded body. The blind copy appeared only in the SMTP envelope. Gmail authentication, reputation and placement remain unmeasured. The approved live helper requires one account, and the running profile has two.
- Headless dwl at 1366 × 738 with Papirus-Dark and 60 invented messages. The T67 window drew toolbar and sidebar icons with both daemons. T67 returned attachment metadata on all 60 rows, with 11 containing attachments. T65 returned no attachment field, and the paperclips were absent. A read-only empty-mailbox query to the user's running daemon returned the newer unread-count field. That rules out the T65 capability gap for this running daemon.
- Imported a synthetic HTML message into loopback Dovecot with a data-URL PNG, a `cid:` PNG, and a remote URL. The T67 window drew the 48 × 32 data image, listed the CID file as an attachment, and drew empty frames for both the CID and remote images. The reader displayed the sender initial and toolbar icons. The first pointer injection left the window in the inbox, so it was repeated with a delay between moving and clicking. The screenshot and pixel check confirmed 1,536 pixels of the data image's color and none of the CID image's color. This reproduces the documented [HTML limit](../design/user-interface.md#html-mail).
- No Cargo or Nix build, source changes, or live send. The running user daemon was left in place.

### T69 • WebKit CID preview probe

2026-12-27 • Compiled a standalone C probe with the existing `nix develop --offline` shell against WebKitGTK 2.54.5 and GTK 4.24.1. Used headless dwl, a private D-Bus session, and an isolated network namespace. The first PyGObject harness failed against mismatched local typelibs, so the probe called the linked C API directly.

- Registered `cid:` with an in-memory image response under two separate settings. With Aether's ordinary filter and CSP, no CID request reached the callback. With an image-only `cid:` allowance and its matching content filter exception, the plain and percent-encoded image IDs reached the callback unchanged after the scheme name, the unknown ID hit the explicit missing response, and the CID frame request never reached the callback. A repeat with the matching navigation policy also confirmed that top-level CID navigation was denied before the handler in both views. Both runs passed their assertions. The source is in a temporary directory outside the repository.
- This verifies the renderer API and request routing, including the encoded form needed by RFC 2392. It does not exercise the app's attachment fetch, cancellation, or a real mailbox. The harness used no provider requests. Project Rust code and the live trial daemon were untouched.

### T70 • Show attached images

2026-12-27 • Approved in [ADR-0029](../decisions/ADR-0029-attached-images.md). The packaged prototype fetched the correct part but painted white in the separate WebKit view on dwl. Making that view visible before loading, disabling compositing in the isolated trial, and removing the old renderer before opening the preview did not resolve it. A standalone user stylesheet painted the synthetic image as a data URL under the existing reader policy. The app now uses that method. The original reader still blocks `cid:`, remote content, scripts, and frames.

- Window Clippy with warnings denied and all 18 window tests passed in the pinned dev shell. Tests cover one-pass CID decoding and escaping the literal URI in the selector. Daemon checks cover Content-ID metadata for an IMAP MIME part behind a long attachment, JMAP part metadata, and the legacy and opt-in IPC envelopes. A cached workspace audit reported the existing unmaintained `chrono` warning (RUSTSEC-2026-0543).
- An isolated dwl and Dovecot trial showed the data image by default and two references to the attached PNG after `Shift+V`, with a single attachment piece read. The loopback remote-image endpoint received no request. Delayed attachment responses released after leaving the reader and after locking did not show the image. Reopening restored the ordinary view. In one debug run the first preview pixel was observed within 680 ms including screenshot polling. Summed process-tree RSS was 486,864 KiB before and 492,308 KiB after preview across eight processes. RSS includes shared pages, and this single sample is not a resource baseline.
- A second Dovecot fixture assigned the same CID to different images in two messages. While the first image was in flight, switched to the second and released the delayed reply. Neither preview appeared. After a new explicit action only the second image appeared. The earlier concurrent workspace run tripped the SMTP timing assertion in `content_gives_up_only_when_the_server_stops`. The exact test passed when rerun by itself.
- A JPEG appeared after the same action and was hidden on reopen. A PNG larger than one piece, with size unknown in the listing, was skipped after one read while the ordinary reader stayed usable.
- Stalwart likewise returned the CID only for the opt-in list and supplied the complete PNG through the standard attachment download path. The isolated dwl trial displayed both references after the action, removed the preview after reopening and locking, and did not contact the remote-image endpoint. No provider or profile used for daily mail was accessed or changed.
- Final `nix flake check --offline -L` passed formatting, Clippy, all 253 enabled workspace tests, and the optimized build. One pre-existing measurement remained ignored. `nix build --offline --no-link --print-out-paths` returned `/nix/store/mx4fax0xp82xk8cqxaaj6izb5mgv4dd4-aetherd`. Smoke tests of that exact package on isolated dwl with Dovecot and Stalwart again verified that both CID image references display after the action, previews clear on reopen and lock, and the remote-image endpoint receives no request. The Dovecot run also repeated cancellation with a delayed attachment response. In that one release run the first preview pixel was observed within 658 ms, including screenshot polling. Summed process-tree RSS was 487,452 KiB before and 493,616 KiB after preview across eight processes. These figures are single observations, with shared pages counted in multiple processes.

### T71 • Composer file picker and HTML canvas

2026-12-27 • The user approved a composer file picker and asked to match the HTML reader canvas to the window theme. The user also reported an outgoing image missing at the receiver and supplied screenshots of missing logos in a separate incoming message. The screenshot of the reply contained the original plain-text quote. Neither original message was inspected.

- **Attach** and `Ctrl+O` now open a GTK view of local folders. It selects multiple files and passes them to the existing attachment queue. Typed paths and drag-and-drop still use that queue. Browsing stays inside the window and requires no portal, dependency, profile, or IPC change. A typed path check used to run before Send saw an attachment in progress. The composer now guards Send while the check is pending and cancels the pending result if the path field closes.
- Isolated dwl and loopback TLS SMTP received the selected PNG and text file in a single message. Both decoded to the original bytes. The receiver reported `image/png` for the image.
- A synthetic fixture delayed the existing typed-path file check by 2.5 seconds. Sending before the check finished showed the pending-attachment notice. After the file appeared in the draft, the receiver got exactly one message with the original PNG bytes. `Escape` dismissed the picker and `Ctrl+L` locked the synthetic profile and dismissed it.
- The WebKit surface is transparent and the default document colors use a dark scheme. On isolated dwl, the default HTML canvas and its surrounding GTK surface both sampled `#101113`. A sender-styled panel kept `#e0ded0`. The CSS color scheme supplies default colors, including legible light text. The message HTML is rendered as supplied. [CSS color scheme](https://developer.mozilla.org/en-US/docs/Web/CSS/Reference/Properties/color-scheme)
- A Dovecot fixture reproduced both kinds of image placeholder. T70’s explicit preview displayed the attached PNG, producing all 1,536 expected pixels. The separate remote image endpoint received no request. The screenshots alone cannot establish how the real logos are referenced. CID previews require a compatible window and daemon. Remote images stay blocked by the reader policy.
- `cargo fmt --all -- --check`, workspace Clippy with warnings denied, the debug window build, and `nix flake check --offline --no-build` passed. This dwl trial used the debug window and the T70 packaged daemon. The GUI assertions passed before the harness reported its cleanup error from stopping an already terminated SMTP fixture.
- `cargo test --workspace --locked --offline` passed 253 tests with one pre-existing ignored measurement. `cargo audit --no-fetch` passed with the existing `chrono` maintenance warning, RUSTSEC-2026-0543.
- After the user found that their launcher still opened T67, `nix build --offline --no-link --print-out-paths -L .#default` produced `/nix/store/5bk5cvp1mhrjarlxycni25nyw3jf2mdn-aetherd`. Formatting, Clippy, all 253 enabled tests and the optimized build passed. A copy of `gmail.sh open` started that packaged window with a T67 daemon on isolated dwl. Loopback SMTP received the selected PNG and text file byte for byte. With the user's approval, `.cargo/gmail-trial/aether` was switched to T71. The T67 rollback link is still present. The live Gmail daemon kept the same process ID across the switch.

### T72 • Resume queued changes after a full scan

2026-12-27 • The user approved fixing the extra poll wait after a scan. The write queue was checked before pulling a folder, so publishing the scan could unblock a change after the check had already happened. The same visit now checks again after the scan is published and the catch-up pages are committed. A second expired write releases the claim, resets the folder, and takes the existing account backoff. Server pauses, undo windows and uncertain-write handling still apply. The task visits folders serially, so work in other folders can still wait for a long scan. [Adapter contract](../design/provider-interface.md#writes)

- Replaced the timing-sensitive T61 scan test with a scripted test that checks the exact order of calls. The test failed with the old scheduler after the scan and catch-up completed without a second write. With the fix it verified the same-round write and confirmed that the repeated-expiry case preserves the blocked intent and returns the backoff error.
- Formatting, workspace Clippy with warnings denied, and `cargo test --workspace --locked --offline` passed in the pinned dev shell. All 253 enabled tests passed and one existing measurement stayed ignored. Cached `cargo audit --no-fetch` reported the existing `chrono` maintenance warning. `nix flake check --offline --no-build` evaluated successfully. Verification used synthetic data and loopback fixtures.
- 2026-12-28 • `nix build --offline --no-link --print-out-paths -L .#default` passed formatting, Clippy, all 253 enabled tests and the optimized build. It produced `/nix/store/bbqfdzirdwn0w39gfl3c8pj3d3yy44xf-aetherd`. T71 shut down cleanly in a disposable profile, and T72 reopened the same profile and synced both synthetic accounts. The launcher moved to T72 at the user's request. The live daemon shut down through its control socket, and T72 restarted with the same profile path, reported locked, and registered its sleep inhibitor with logind. The T71 rollback link is retained.

### T73 • Reconnect check at Gmail

2026-12-29 • The user asked an agent to run the check that the handoff proposed. Partial result: the star that was set without a network reached Gmail once and nothing was lost, but only 2 to 3.5 minutes after Wi-Fi was back, and Aether called itself up to date all the time. [D54](../research/protocol-trials.md#d54--a-star-without-a-network-at-gmail) has the times and the likely cause, a call without a limit on silence. No code changed.

- The new step `offline` of the local `try.py` was tried first against a stand-in for `mail.sock`: it changed only its own mail, and a separate process turns the network on again if the script is killed. The stand-in run with a star that never arrives was cut off by its own time limit before the end. The local Dovecot of the older trials is no longer in the Nix store, so nothing was tried with a real local server.
- The user first reported that the check had worked and then called that a wrong click. The recorded state showed no Wi-Fi drop, so nothing of it was written down.
- Left at Gmail: the two mails of this trial. `try.py clean` removes them for good and needs the user's yes.

### T74 • A limit on silence in a call

2026-12-29 • The user approved the fix for [T73](#t73--reconnect-check-at-gmail), without a rollout. A call whose connection died waited for the 5 minutes of the whole call. Now a server may send nothing for 60 seconds while it owes an answer (`ANSWER_LIMIT`), over IMAP and JMAP. Every byte that arrives starts the time again, so a long scan is not cut off. `IDLE` and the event source have limits of their own and are unchanged. So are uploads and SMTP, because what is still on its way out looks like silence. No new package, profile version or window code.

- Three new tests: a connection that dies in the middle of an IMAP answer, the same over JMAP before and during the answer, and a slow list and a slow upload that must not be cut off. With the old limits put back the first two failed, and without the exception for uploads the third did.
- In the pinned dev shell: formatting, workspace Clippy with warnings denied and `cargo test --workspace --locked` passed, 256 tests, one existing measurement ignored. `cargo audit --no-fetch` reported only the known `chrono` warning.
- The build disk came back from a suspend as a new device and was mounted at a path with a `1` at the end. The user approved that path for these runs through `CARGO_TARGET_DIR`. The 10 tests in `tests/daemon.rs` failed there at first, because their program had the old path built in. `touch crates/daemon/tests/daemon.rs` corrects that, and is needed again once the disk has its old path back.

Not checked: Gmail with this build, `nix flake check`, `nix build`, and a server that is really slow. 60 seconds is a choice and not measured.

### T75 • Rollout of T74 and the check at Gmail

2026-12-29 • The user asked for the rollout, the deletion of the two mails of T73 and the same trial again. `nix build --no-link -L .#default` passed with all 256 enabled tests and without a build of WebKit. It produced `/nix/store/42sil4wwkbn63zgn9ll7bg3d07bmps7n-aetherd`. The outbox was empty, the T72 daemon stopped through its control socket, and T74 started with the same profile, locked and registered with logind. `aether` and `aether-t74` link to it, and `aether-t72` stays for going back. The user unlocked it. The T72 window stayed open.

**Passed** ([D55](../research/protocol-trials.md#d55--the-same-with-a-limit-on-silence)): Aether noticed the outage after 60 s, and the star was at Gmail 27 s after Wi-Fi was turned on, instead of more than 2 minutes.

- `try.py clean` deleted the two mails of T73 for good, and later the two of this trial, each time as the user asked.
- The process that turns Wi-Fi on again in an emergency kept the output of `try.py` open for a minute. Corrected in the local script and not run since.
- `nix flake check` was not run.

### T76 • Suspend check at Gmail

2026-12-29 • The user asked for the check and approved the suspend. **Passed** ([D56](../research/protocol-trials.md#d56--a-star-right-before-a-suspend-at-gmail)): Aether was locked after waking, and a star set 0.03 s before the suspend was at Gmail about 10 s after the unlock. No code changed.

- The steps `sleep` and `woke` were tried first against a stand-in for `mail.sock`, without a real sleep.
- **The build disk survived this suspend,** because it was unmounted before and mounted after it. It came back as `sdb1` instead of `sdc1`, under its usual path. Without that, the same change of the device leaves a dead mount ([T74](#t74--a-limit-on-silence-in-a-call)).
- `try.py clean` deleted the mail of this trial for good, as the user asked.

### T77 • Folders that take turns

2026-12-29 • The user approved the [proposal](../design/folder-turns.md) as written, steps 1 to 4 ([ADR-0030](../decisions/ADR-0030-folder-turns.md)). The inbox is looked at first and `All Mail` last. Between two folders, and between two pages of a scan, the daemon does what the user waits for. IMAP asks for a scan in parts of 1,000 messages. No new package, profile version or window code, and **no rollout:** the user's Aether still runs T74.

- **One change to the proposal:** the ends of the parts are asked from the server and not worked out, [because](../design/folder-turns.md#what-was-built-differently) mail that stands close together behind a gap would have come in one long part again.
- Seven new tests: the exact order of calls with an opened message, a star, a move and a file during a scan, a user who asks for everything at every page, the look at the inbox, changes that fail in between, mail to send over a shared login, the order of the folders, and a scripted IMAP scan with gaps, an emptied part and two interruptions on one connection.
- The three random tests against a changing IMAP server now also star a message in another folder and open one at every page of a scan. About 890 interruptions ended with the same mail, and each star was sent once, also when its answer got lost. The test server no longer delays small packets, so these tests take 11 s instead of 33 s.
- In the pinned dev shell: formatting, workspace Clippy with warnings denied and `cargo test --workspace --locked` passed, 263 tests, one existing measurement ignored. `cargo audit --no-fetch` reported only the known `chrono` warning. `nix build --no-link -L .#default` passed with the same tests and without a build of WebKit, and produced `/nix/store/627il8gz9g2ry1z8nw0917zf7fbwgd96-aetherd`. `nix flake check --offline` passed.
- **Passed at a local Dovecot** with 20,000 mails ([D57](../research/protocol-trials.md#d57--20000-mails-at-dovecot-with-a-user-who-does-not-wait)). The user approved the download of Dovecot 2.4.5 and three libraries (17 MB) from cache.nixos.org. The scripts are in the untracked `.cargo/webkit-update/trials/turns`.

Not checked: Gmail, the window with this daemon, and JMAP at a real server.

### T78 • Rollout of T77 and the star at Gmail

2026-12-29 • The user asked for the rollout and the test, without a push. The outbox was empty, the T74 daemon stopped through its control socket, and `/nix/store/627il8gz9g2ry1z8nw0917zf7fbwgd96-aetherd` started with the same profile, locked and registered with logind. `aether` and `aether-t77` link to it, and `aether-t74` stays for going back. The user unlocked it. The window stayed open.

**Passed** ([D58](../research/protocol-trials.md#d58--a-star-in-the-middle-of-an-ordinary-look-at-gmail)): a star in the middle of a look was read back from Gmail after 7 to 8 s instead of 35 s, and it was sent within a second. An ordinary look costs as much as before.

- The step `look` was tried first at a local Dovecot, with both builds. The first try found that `aetherd status` says `fetching` only before the first sync, so the step goes by the times of the requests.
- The first try to switch stopped at a check of the script, before it had changed anything: the daemon had been started through the link and not by its full path.
- `try.py clean` deleted the mail of this trial for good, as the user asked.

### T79 • Two proposals and the last checks at Gmail

2026-12-29 • The user asked for research and a plan for the calendar, then the proposal for an external editor, then the open checks at Gmail. No code of Aether was changed.

- **Calendar:** [proposal](../design/calendar.md), evidence [K3 to K5](../research/calendar.md). Three research agents read public pages, and the claims that the plan depends on were read again. Not approved.
- **External editor:** [proposal](../design/external-editor.md), evidence [G7](../research/gui-frameworks.md#g7--an-editor-that-leaves-nothing-on-the-disk--2026-12-29). It corrects G6: a file can be kept out of swap without root. Not approved.
- **Gmail: passed** ([D59](../research/protocol-trials.md#d59--opening-moving-and-a-lost-network-at-gmail)). A look does not hold up an opened file or a move. After Wi-Fi was off for 13 and 101 s, new mail came by itself again.
- The first two rehearsals of the step `idle` said that a mail was missing which was there. The script stopped too early, and it took a mail for unsent that only had no folder for its copy.
- Wi-Fi was off for 113 s altogether, as the user had agreed to.
- `try.py clean` deleted the four mails of this trial for good, as the user asked.

### T80 • An external editor

2026-12-29 • The user approved the [proposal](../design/external-editor.md) as recommended ([ADR-0031](../decisions/ADR-0031-external-editor.md)). All three steps are built. Only the window changed. [What it does and what differs](../design/external-editor.md#built).

- **Tests:** `cargo test --workspace --locked` passed with 267 tests, one more ignored as before, 4 of them new. Clippy, the format and `cargo audit` are clean but for the known `chrono` warning. `nix build` passed with the same tests in 36 minutes beside other work, and `nix flake check` passed. The package is `/nix/store/axyizlycfylkkmm3n0cflsiyraianrxl-aetherd`.
- **The real window on an invisible dwl:** `.cargo/webkit-update/trials/editor/run.sh NAME EDITOR TERMINAL [parts]`, about a minute each. Neovim, Vim, Helix and nano in `foot`, Neovim in `kitty`, and Neovim with a copy of the user's settings (`OWN=1`). Vim and Helix were fetched for that, 29 MB, and nothing was installed.
- **Found by reading the change again:** if a lock failed, the last look at the file could be forgotten, and an older text would have come back. The page itself is asked now.
- **Found by a picture:** Aether's window was cut off on half a screen, before this change too. Corrected here.
- **The first runs of the trial failed for reasons of its own:** it typed before the page was there, and with a key of the window manager that the user does not have.

Not rolled out. `aether-t80` in `.cargo/gmail-trial` is the new package, and `aether` still points at T77. `gmail.sh` sets `VISUAL=nvim`, which only the new one uses.

### T81 • Dark mail

2026-12-29 • The user showed a mail with missing text and asked for the cause. Since [T71](#t71--composer-file-picker-and-html-canvas) mail got light text to fit the dark window, and this one has a white background and names no colour for its text ([G8](../research/gui-frameworks.md#g8--designed-mail-on-a-dark-page--2026-12-29)). The mail itself was not opened. The user chose to have every mail darkened and approved the [proposal](../design/dark-mail.md) ([ADR-0032](../decisions/ADR-0032-dark-mail.md)). [What was built and what differs](../design/dark-mail.md#built).

- **Tests:** `cargo test --workspace --locked` passed with 269 tests, one more ignored as before, 2 of them new. Clippy, the format and `cargo audit` are clean but for the known `chrono` warning. `nix build` passed with the same tests in 33 minutes, and `nix flake check` passed. The package is `/nix/store/6386jvhkv66qnqs3v5igmp51m07ax0db-aetherd`. It has the editor of [T80](#t80--an-external-editor) too.
- **The real window:** ten invented mails, and the package once more with dark mail and the editor.
- **Found by a trial:** a mail that was dark already was seen light for 50 ms. The first explanation, that WebKit needs a little longer, was wrong, and waiting did not help. The record of the colours over time showed the cause.
- **Found by reading the change again:** text that a sender made light for dark windows would have become dark. The first correction looked for the word "background" and failed, because the invented mail has that word in its text. Now the picture decides.

Not rolled out and not pushed. `aether-t81` in `.cargo/gmail-trial` is the new package, and `aether` still points at T77.

### T82 • Rollout of the editor and dark mail

2026-12-29 • The user asked for the rollout of both, without a push. `aether` in `.cargo/gmail-trial` now links to the package of `aether-t81`, which is what commit 4c48493 builds. `aether-t77` stays for going back.

- No window of Aether was open. The next one is the new one.
- Only `crates/window` differs from T77, so the daemon was left running and unlocked. The new `aetherd status` works with it.
- Neovim and `foot` are on the search path of the user's session, so `Ctrl+E` finds both.

Not checked: the new window on the user's screen and with real mail. That is the user's part.

### T83 • Pictures from the internet

2026-12-29 • After the rollout the user missed the logo and an icon in a real mail, and showed how another program displays it. They chose to have pictures loaded always and approved the [proposal](../design/remote-pictures.md) with both exceptions and the changed words in PROJECT.md and AGENTS.md ([ADR-0033](../decisions/ADR-0033-remote-pictures.md)). [What was built and what differs](../design/remote-pictures.md#built). The user's mail was not opened.

- **Tests:** `cargo test --workspace --locked` passed with 276 tests, one more ignored as before. 8 are new, and one went with the old key. Clippy, the format and `cargo audit` are clean but for the known `chrono` warning. `nix build` passed with the same tests, and `nix flake check` passed. The package is `/nix/store/l00bgp3gx498jf5504kj91j62jxfhy0m-aetherd`.
- **The real window and daemon,** both from the package, with a mail server and a picture server on the same computer and no network: all checks of `look` and `hard` passed.
- **Found by a trial:** WebKit showed the logo of one mail in the next one.
- **Found by reading the change again:** a mail with thousands of colours that never end could have kept the window busy.
- **Found by the full suite:** a new test expected the wrong text. It had been changed after its last run.
- **Mistakes of the trial:** its first run pressed a wrong key and never opened a mail, so its checks of what must not be loaded had passed for nothing.

Not rolled out and not pushed. `aether-t83` in `.cargo/gmail-trial` is the new package, and `aether` still points at T81.

### T84 • Rollout of the pictures

2026-12-29 • The user asked for the rollout, without a push. The outbox was empty and no draft was open in an editor. The T77 daemon stopped through its control socket, and `/nix/store/l00bgp3gx498jf5504kj91j62jxfhy0m-aetherd` started with the same profile, locked and registered with logind. `aether` links to it, and `aether-t81` stays for going back. The profile was not changed, so the older version can open it too.

- **The window of the user was gone afterwards.** Nothing in the logs says why, and the user may have closed it. In a trial with invented mails, the windows of T81 and of T83 both stayed open when the daemon stopped, and asked for the passphrase after it was back.

Not checked: the new version with real mail. The user unlocks it and looks.

### T85 • Events and their dates

2026-12-30 • The user approved steps 1 and 2 of the [calendar](../design/calendar.md) and wanted them built in the cloud, because a build on the laptop takes half an hour ([ADR-0034](../decisions/ADR-0034-calendar.md)). This is step 1. [What was built](../design/calendar.md#step-1--events-and-their-dates--2026-12-30).

- **The trial:** [K6](../research/calendar.md#k6--the-dates-of-a-series--2026-12-30), 35,000 random rules and series against `python-dateutil`. It takes about a minute, and the same number gives the same cases.
- **A crate of its own,** `aether-calendar`, because the trial has to use the same code as Aether.
- **Found by the trial in the own code:** an event with an absurd length was not shown at all, and nothing said so.
- **Found by reading the change again:** a series with more than 1 MiB of changed dates would have been left out as one event that is too large. Each changed date is an event of its own now.
- **Mistakes of the trial itself:** its first expected dates were cut off after 400, `dateutil` knows no summer time after 2037, and one hard case was worked out wrong. The text of RFC 5545 could not be opened there.
- **Tests in the cloud:** the format, Clippy for the whole workspace with the window, and the tests, 11 of them new. The unpatched WebKitGTK 2.54.3 of the pinned nixpkgs came ready-made, so the window was compiled there too. 286 of 287 passed at once. `what_the_editor_saves_comes_back` in the window failed in some runs and passed in others. The window was not changed.
- **`cargo audit`** passes with two warnings: the known one about `chrono`, and that `field-offset` 0.3.7 was withdrawn by its author. That package comes with GTK and was here before.

### T86 • Calendars from a link

2026-12-30 • Step 2 of the [calendar](../design/calendar.md), approved with [T85](#t85--events-and-their-dates) and built in the cloud too. [What was built and what differs](../design/calendar.md#step-2--calendars-from-a-link--2026-12-30). Only invented calendars and local servers were used.

- **Tests:** 299 and one ignored as before, 12 of them new and 11 from T85. In the last run of all at once 298 passed. `a_file_takes_turns_with_changes_and_texts` failed, as it did on the untouched `master` in the same container, and passed by itself. The editor test of T85 failed in one of two runs. Clippy for the whole workspace, the format and `cargo audit` pass, with the two warnings of T85.
- **The real window and daemon** on an invisible screen (Xvfb) in the cloud, with an HTTPS server on the same computer: adding a calendar in the terminal and in the window, a bad link, a wrong certificate, the list, an open event, a window of 540 points, removing, a lock and an unlock. The names that a screen reader gets were read over AT-SPI. For that a changed copy of the daemon was used, which may ask this computer and needs no logind. The window was the real one.
- **Without time zones on the system,** as in a build with Nix, the new tests pass too.
- **Measured** with a full calendar of 4 MiB in a release build ([numbers](../design/calendar.md#step-2--calendars-from-a-link--2026-12-30)).
- **Found in the real window:** it said "Nothing in the next 30 days" about a calendar that was never here.
- **Found by reading the change again:** new mail built the list of dates again, and a screen reader would have read out the line each time.
- **Mistakes of the trial:** its first certificate was one that no program accepts, which showed that the window says so, and a wrong key was pressed in the form.

**To do on the laptop:** `nix build` and `nix flake check` were never run for this, because they would have compiled WebKitGTK. The window was compiled with GTK 4.24.1 and the unpatched WebKitGTK 2.54.3 of the pinned nixpkgs. The profile of the user becomes v11 with the first unlock of the new version, so a rollout keeps `aether-t83` for going back together with `profile.v10.db`.

### T87 • The calendar on the laptop

2026-12-30 • The branch `calendar` from the cloud session was checked on the user's laptop, as the user asked. Its first push had been refused, until the user gave the GitHub app access. No code was changed.

- **Read:** the storage with its migration, the requests, the questions on the socket, the date code and the page. Nothing had to be corrected. The [standard](../research/calendar.md#k7--the-four-readings-in-the-standard--2026-12-30) agrees with two of the four open readings and leaves two open.
- **Tests:** 299 passed and one ignored as before, in a single run, twice. Clippy and the format are clean. `cargo audit` names `chrono` as before, and `field-offset`, which came with GTK and was withdrawn. `nix build` and `nix flake check` passed without a build of WebKit. The package is `/nix/store/0nsnagg8c68d5114vh68y82kgyyr1pzp-aetherd`, linked as `aether-t86`.
- **The real window and daemon** from the package, on the invisible screen, with a profile that `aether-t83` had made and an invented calendar server: `.cargo/webkit-update/trials/calendar/window.sh NAME APP DAEMON OLD-DAEMON look|hard`.
  - The v10 profile was taken over, with a copy. `aether-t83` refuses it then, and opens the copy.
  - A calendar was added through the form. Left out, moved and cancelled dates, whole days and a night were right, and what is not understood was marked.
  - Half a file, a page for signing in, more than 4 MiB, a server that hangs, a redirect that leads home and a link that is gone each had their own state. Mail came meanwhile after 1.5 s, and a lock took 0.01 s.
  - With 8,100 events of 3.6 MB the list took 2 ms.
  - The link was in no output and in no file.
- **The trials of pictures and dark mail** passed too, because they share the requests and the window.

Not checked: a real calendar, how fresh Google's link is, and Orca. Nothing is merged or rolled out.

### T88 • Rollout of the calendar

2026-12-30 • The user asked for the rollout, before any merge. The outbox was empty and no window was open. The daemon of T83 stopped through its control socket, and `/nix/store/0nsnagg8c68d5114vh68y82kgyyr1pzp-aetherd` started with the same profile, locked and registered with logind. `aether` links to it.

**The first unlock turns the profile into v11** and leaves `profile.v10.db` beside it for 7 days. `aether-t83` cannot open the profile after that. To go back: stop the daemon, move `profile.db` with its `-wal` and `-shm` away, copy `profile.v10.db` to `profile.db`, and point `aether` at the package of `aether-t83`. Local changes since then are lost, such as drafts. This was tried with an invented profile ([T87](#t87--the-calendar-on-the-laptop)).

**The real profile** is unlocked and v11, with its copy beside it and all of its mail. The log has three lines of SQLCipher about page 1. A wrong passphrase leaves the same ones in an invented profile, and the right one leaves none.

Not checked: a real calendar. When the user asked for the pull request, there was no calendar in the profile yet.

### T89 • A clearer window

2026-12-30 • The user asked for a UI redesign. The [GTK window](../design/user-interface.md#the-look) keeps the dark two-pane layout and keys of ADR-0028. The inbox and reader share local sender initials. Account addresses have more room, long subjects wrap in the reader, and spacing and emphasis carry through Compose, Calendar, Accounts, menus and unlock. The daemon and its interfaces are unchanged.

- Compared the installed T86 window and the new debug window with the same invented mail on a private dwl display at 1366×768. Both sample addresses now fit in the sidebar and the list. Taller rows cost about three visible messages. Checked smaller layouts down to 540 pixels, including actions at 805 pixels with the sidebar open. Checked the calendar with invented events over a local test socket.
- With the synthetic daemon and a disposable profile, unlocked, selected an account with Ctrl+1, clicked the star and verified that the message stayed unread, opened mail, saved a draft and left Compose, opened Accounts and locked again. AT-SPI showed the draft count and no sample mail or addresses after locking. No GTK style errors or criticals. The isolated session reported portal and Mesa warnings.
- In `nix develop`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo build --locked -p aether-window` and `cargo test --locked -p aether-window` passed on the final source, including 27 window tests. `cargo test --workspace --locked` was interrupted with SIGTERM. The furthest run passed 289 tests, one ignored, before the daemon integration tests. Completed those with `cargo test --locked -p aetherd --test daemon` (11 passed) and `cargo test --workspace --locked --doc` (no doctests). The final account row change was covered by the window rerun and the display checks.
- `cargo audit` reported the existing warnings for unmaintained chrono and yanked field-offset. `nix flake check --no-build` and `nix build --no-link --dry-run` passed. No dependencies or packaging changed. Skipped a full Nix build, live accounts, sending and Orca. No installation or push.

**Timestamp follow-up • 2026-12-30.** The first T89 review missed a clipped pixel across the tops of digits in the list and reader. On dwl at 1× with Adwaita Sans 11, Cairo drew that row and the default GTK renderer lost it. Both timestamps now use 0.94em. The list reserves ten characters for a full date because 76 pixels cut off the day. Long senders or subjects can shorten a little sooner.

Checked the rebuilt window on invented mail with the default renderer. The digits in `01:54` occupied all 11 pixel rows in the list at 1366, 680 and 540 pixels and in the reader at 1366 and 680. All ten characters of `2025-10-30` appeared at each list width. In `nix develop`, the locked window build, formatting, strict Clippy and 27 window tests passed. No full workspace or package rerun for this display change. Other fonts and scales remain untested.

### T90 • An audit and its first fixes

2026-12-30 • The user asked for an audit of the whole repository. It covered the source at 1e5029f, before T89, and found six problems. The user then let the first three be fixed.

|Problem|How it was shown|Now|
|---|---|---|
|Taking a move or a star back between the look at the queue and its claim was confirmed, and it was sent all the same. That included deleting for good|The request was put between the two steps on the storage thread|Both are one step for the storage thread ([design](../design/moving-mail.md#built))|
|A trash or archive that was renamed on the server kept its role. With two of them Aether refused to delete or archive, until the account was removed|Two rounds with another folder name, for folders as in IMAP and for mailboxes as in JMAP|What the server does not list any more loses its role. Spam keeps it, or its pictures would be loaded|
|After an answer that took longer than 15 s, the window took it for the answer to its next question, and so on|A daemon that answered after 16 s|The window opens a new connection, so an open draft stays. Not if the daemon ended the old one, as a lock does|

Each has a test that failed on the old code: `what_is_taken_back_at_the_last_moment_is_not_sent`, `a_mailbox_that_is_not_listed_any_more_loses_its_role` and `a_late_answer_is_not_taken_for_the_next_one`. The scripted server in `turns.rs` now lists the trash that its test moves mail to. Before, the test stored one that the server did not have.

The other three, a clock that was ahead when mail was sent, one more test that depends on timing and the cost of the unread count, are fixed in [T91](#t91--the-rest-of-the-audit).

**Checked:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, and 303 tests passed in split runs, one ignored. `cargo audit` ran for the audit, with the two known warnings, and no package changed since.

**Not done:** no rollout, no live account, and the window was not started. `nix build` was skipped. The renaming was not tried at Gmail, whose folder names should change with its language.

### T91 • The rest of the audit

2026-12-30 • The user asked for the other three problems of [T90](#t90--an-audit-and-its-first-fixes) too. One had another cause than the audit said, and one could be helped only a little.

**A clock that was ahead.** A mail waits 10 seconds, so that it can be taken back. That is stored as a time of day. If the clock was hours ahead then and is corrected, the mail waited for hours, and the outbox said "Leaves in a moment". Now no wait is longer than the longest that is ever asked for: 10 seconds for what was never tried, and 16 hours after a failed attempt. The daemon hands both limits to storage, so there is no second copy of the 10 seconds. The mail can still be taken back after the correction.

**The picture test was right.** `a_picture_is_loaded_within_limits_and_says_little` failed in 4 of 18 runs with six at once. The audit blamed the 2 seconds that a download has in tests. With 10 seconds it still failed in 4 of 72, once within 0.14 s. After a redirect to the same server the next request could go out on the old connection. A server that has closed that one meanwhile never answers, and nothing is tried again. So a picture or a calendar behind such a redirect was sometimes missing for users too. Each request has a connection of its own now, which costs one more handshake per redirect. The test server keeps the old connection open without an answer, which failed every time before. After that, 72 of 72 runs under load passed.

**The unread count.** For 20,000 invented messages in two inboxes, the installed T86 and a build of this source one after the other. That build still had the larger page cache, which made no difference (below):

|What|T86|Now|
|---|---|---|
|List without the count|25 ms|26 ms|
|List with the count|76 ms|67 ms|
|Lists asked for after one star|3|2|

The count is one statement and not 40. Reserving a change no longer tells the window, because no list shows it. **A larger page cache does not help.** In a benchmark that only reads it halved the time, but every new list follows a write, and SQLite then drops the reader's whole cache. With a write before each read, 16 MB took 28.7 ms and the usual 2 MB took 27.6 ms. More would need an index of unread mail in the profile, and with it a new profile version.

**Checked:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, and 305 tests passed in two halves at the same time, one ignored. No package and no profile version changed.

**Not done:** no rollout, no `nix build`, no live account and no real calendar link. The window was not started.

### T92 • Rollout of T89 to T91

2026-12-30 • The user asked for the new version. `nix build` at 73bbf4d passed with 305 tests, one ignored, and compiled no WebKit. The outbox was empty, there were no drafts and no window was open. The daemon of T86 stopped through its control socket, and `/nix/store/gq3y6r7kx1ksp4j8fg21qy4raqgmhlvs-aetherd` started with the same profile, locked and registered with logind. `aether` links to it, and so does `aether-t91`.

**Going back** needs no copy of the profile, which stays v11: stop the daemon, point `aether` at the package of `aether-t86` and start it again.

Not checked: the first unlock with it, which only the user can do, and the window on the user's screen.
