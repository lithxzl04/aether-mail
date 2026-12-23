# Handoff • 2026-12-24

## Start here

All steps of the [connection design](design/connections.md#order-of-work), the [IMAP comparison](design/uid-comparison.md#order-of-work) and [rejected IMAP answers](design/rejected-answers.md) are done. [D36](research/protocol-trials.md#d36--dovecot-without-qresync) and [D38](research/protocol-trials.md#d38--the-subject-header-against-dovecot) checked them on local Dovecot. Nothing is claimed.

**Pushed:** everything up to `626b4aa` (HTML mail). Later commits are local. Ask before pushing. A normal push is enough.

**In the working tree, not committed:**
- `flake.nix`: the [WebKit update](#first-finish-the-webkit-update). Compiled, not tried.
- `research/`: notes D46 (one attachment over IMAP), G5 (links, saving and the desktop portal) and V5 (first account and OAuth). Another session wrote them on 2026-12-24. The session that wrote this handoff has not checked them. Read them before saving attachments, and commit them on their own.

## First: finish the WebKit update

The pinned nixpkgs has WebKitGTK 2.54.3 with known holes ([why it matters](design/connections.md#still-open-before-a-real-account)). The change to 2.54.5 waits in [nixpkgs 596781](https://github.com/NixOS/nixpkgs/pull/596781), so the user chose to compile it on the laptop. `flake.nix` makes the same change and leaves out the debug information. It uses the package of nixpkgs again as soon as that has 2.54.5 or newer.

**Done:** compiled without errors on 2026-12-24, in 4 hours. `nix develop` and the Nix check find this build.

**Do not cause a second build.** Any change to the WebKit part of `flake.nix`, or a new nixpkgs without 2.54.5, compiles for 4 hours again. Check first with `nix build --no-link --dry-run .#devShells.x86_64-linux.default`: no `webkitgtk` may be in the list. A link in `.cargo/webkit-update/` protects the build from the weekly clean-up. That folder is local and also has the trial scripts, with a README.

**Left to do:**
1. In `nix develop`, build with `cargo build --release --locked --offline`. Confirm with `ldd` that `aether` uses 2.54.5.
2. Repeat the window trials of [T55](logs/index.md) as the README describes: remote addresses, name lookups, memory, a crash, a lock.
3. Run fmt, clippy, all 188 tests and `nix flake check` on the staged `flake.nix`.
4. Correct what says that the version is too old: [connections](design/connections.md#still-open-before-a-real-account), [user interface](design/user-interface.md#html-mail), [status](status.md), [G4](research/gui-frameworks.md#g4--html-mail-in-the-real-window--2026-12-24) and this file. Add a log entry and commit it with `flake.nix`.

Until then no real account may be connected. Connecting one stays the user's decision afterwards too.

**Is the update needed although scripts are off?** Yes. The sources of 2.54.3 and 2.54.4 were compared. Two of the faults need JavaScript, which a mail cannot run here. A third could not be found in the changes. Other corrections are in code that plain HTML reaches.

## State

**What the daemon does now:** `aetherd serve` contacts no IMAP or JMAP server. `aetherd serve --sync` syncs the stored accounts, for test accounts only ([why](design/connections.md#accounts-in-a-session)). To try it by hand with a test certificate, set `SSL_CERT_FILE` for the daemon ([D34](research/protocol-trials.md#d34--the-daemon-against-dovecot-and-stalwart)).

**Locking with the desktop session** is done ([ADR-0016](decisions/ADR-0016-session-lock.md), [T42](logs/index.md)). `aetherd unlock` now needs logind on the system bus. The tests use a private bus and an invented logind, set through `DBUS_SYSTEM_BUS_ADDRESS`.

**Next:**
1. The window. GTK4 is approved ([ADR-0017](decisions/ADR-0017-user-interface.md)). [How it reads mail from the daemon](design/reading-mail.md) is approved too ([ADR-0018](decisions/ADR-0018-reading-mail.md)). Both are built as far as the list and plain text ([T43 and T44](logs/index.md)). The program is `aether` ([what it does](design/user-interface.md#what-is-built), [how to try it](../README.md#try-the-window)). Marking as read and starring are done too ([ADR-0019](decisions/ADR-0019-changing-flags.md), [T45](logs/index.md)). So are archiving and deleting ([ADR-0020](decisions/ADR-0020-moving-mail.md), [T46](logs/index.md), [design](design/moving-mail.md#built)). Choosing a mailbox, the way back from the trash and the archive, and deleting for good are done as well ([ADR-0021](decisions/ADR-0021-deleting-for-good.md), [T47 to T49](logs/index.md), [design](design/deleting-for-good.md#built)). **Next is the text of a message,** which real servers' mail does not have yet. It is approved ([ADR-0022](decisions/ADR-0022-message-text.md), [design with the order of work](design/message-text.md#order-of-work)) and its first step is built ([T50](logs/index.md)): IMAP mail has sender, readable subject and time. The second is built too ([T51](logs/index.md)): schema v9 has a table for fetched texts and lists what is missing. The third fetches and reads them ([T52](logs/index.md)). The fourth shows what is missing and lists attachments, and an opened message comes first ([T53](logs/index.md)). The fifth, a check with damaged mail and broken connections, is done too ([T54](logs/index.md)). HTML mail is shown with WebKitGTK ([T55](logs/index.md), [design](design/user-interface.md#html-mail)). **After the WebKit update, saving attachments is next,** which also brings the pictures that a mail carries with it.
2. The user's decision about a first test account at a hosted provider (backlog I). [Before that](design/connections.md#still-open-before-a-real-account) the [WebKit update](#first-finish-the-webkit-update) has to be finished.

Do not lock the user's screen or suspend the laptop without asking.

The next migration has to treat its copy like [this one](design/migration-copy.md).

A scratch copy of the tree that uses the same `.cargo/config.toml` builds to the same file names as the repository. Touch the sources afterwards, or cargo may run the program from the copy.

When checking with Nix, confirm that the log is new and that the built source equals the tree. In steps 2 and 4 an old log looked like a new one, because zsh does not overwrite files with `>`.

[ADR-0005](decisions/ADR-0005-lock-and-cancellation.md) is complete: Tokio network tasks, `lock.sock`, a lock that cancels an unlock in progress, and a lock that interrupts a running storage transaction ([T13](logs/index.md)).

## W9 implemented • 2026-12-22

Schema v2 publishes a rescan by moving the scope's visible generation, and the daemon writer removes replaced rows in 25-row turns between events ([T17](logs/index.md), [design](design/inventory-replacement.md#t17-implementation)). v1 profiles are refused, by the user's exception to ADR-0003. Known limits: rows of an abandoned scan wait for the next publication, there is no staging growth cap, a cleanup turn can still take over a second when it pays for an FTS5 merge or WAL checkpoint (T16), and status latency under contention is unmeasured. Adapters must put the protocol epoch in remote IDs.

## Other storage and daemon work

Decided in ADR-0006:
- core dumps are off ([T15](logs/index.md))
- `cipher_memory_security` was measured in [T18](logs/index.md): writes take about twice as long, and search is unchanged. It is still off, and turning it on needs the user's decision
- a submission in flight on lock gets a short grace period only inside the commit window, implemented in [T21](logs/index.md)
- D-Bus triggers were deferred until before backlog I, and are done in [T42](logs/index.md)
- verified commits are pre-authorized, with the repo-local noreply identity

Still open: final page caps and lock deadline (they need measurement) and backlog G.

## Outgoing mail • 2026-12-22

[ADR-0007](decisions/ADR-0007-outgoing-mail.md) approved the [outbox design](design/submission.md). Step 1 is done ([T19](logs/index.md)): schema v3 holds frozen messages, a per-recipient ledger and the attempt phase, and recovery at open turns an interrupted `sending` into unknown. Step 2 is done ([T21](logs/index.md), [design](design/submission.md#step-2-implemented--t21--2026-12-22)): a daemon task per account, a priority channel, a 2 s lock grace and process-exit crash tests, all against a loopback SMTP script. Step 3 is done ([T23](logs/index.md), [design](design/submission.md#step-3-implemented--t23--2026-12-22)): SMTP over TLS with lettre, whose approval and choices are in ADR-0007. Step 4 (JMAP submission) waits for the backlog C adapter contract. Parallel agents follow the claim rule in [workflow](workflow.md). Ask before pushing.

Page caps (125 changes or 1 MiB) are a written contract only. Never use real mailboxes or credentials. Keep all untracked sources.

## Accounts • 2026-12-22

Backlog H is done for password accounts ([ADR-0008](decisions/ADR-0008-account-passwords.md), [T24](logs/index.md)). Passwords are in the encrypted profile, schema v4, and `aetherd account` edits them while Aether is locked ([commands](design/ipc.md)). At unlock the daemon builds one SMTP transport per account, and connects only when that account has queued mail. No command queues mail yet, so it still sends nothing.

Open:
- OAuth accounts need the user to decide who owns the OAuth registration ([question 3](architecture.md)).
- Nothing checks a login when an account is added. A wrong password shows only when mail is due.

## Protocol research • 2026-12-22

[IMAP trials D9–12](research/protocol-trials.md#d9--imap-reconnect-checkpoint-boundary) are in 40fe46e. [SMTP trials D13–14](research/protocol-trials.md#d14--smtp-loopback-trials) cover partial rejection, cancellation, crash after 250 and bounded retries. Only retry definitively unsent recipients. Preserve unknown outcomes when final acceptance may have occurred. The tests model lock cancellation and use a synthetic file for crash recovery. Encrypted writer integration, daemon lock policy and TLS still need review and approval.

[D15 JMAP loopback](research/protocol-trials.md#d15--jmap-batches-and-download-limits) covers partial batches, replay, expired state and download buffering. All 18 automated protocol tests passed, with the same two cached audit warnings. Run `NO_PROXY=127.0.0.1 cargo test --locked --offline --test jmap` from experiments/protocols in the Nix shell. Avoid running during host benchmarks.

[D16 bounded reads](research/protocol-trials.md#d16--bounded-jmap-response-bodies) reused the existing reqwest package in the isolated tests. All 21 automated protocol tests passed.

[D17 shared accounts](research/protocol-trials.md#d17--shared-accounts-and-small-jmap-limits) tested one-method requests and cross-account rejection. All 24 automated protocol tests passed. Null maxMailboxDepth loses typed Mail settings in jmap-client 0.4.5. Next candidate is session rediscovery with account removal and smaller limits before replay. Production integration, encrypted blob staging and new packages remain outside this trial.

[D18 session rediscovery](research/protocol-trials.md#d18--jmap-session-rediscovery) completed the D17 follow-up. The read model refetches once, checks access again and replays from the original cursor under the new limits. All 26 automated protocol tests passed. Next candidate for backlog C is partial Email/set results and stateMismatch recovery with synthetic pending intent. D18 replay applies only to reads.

[D19 JMAP flag writes](research/protocol-trials.md#d19--jmap-flag-updates-and-partial-results) covers partial Email/set receipts and readback after stateMismatch. All 33 automated protocol tests passed. The pinned builder emits false for keyword removal. Use explicit null in the trial. Next candidate is readback after a lost flag-write reply with a newer local edit. Keep unknown effects out of automatic replay.

[D20 flag readback](research/protocol-trials.md#d20--flag-readback-after-a-lost-reply) covered edits queued after a truncated Email/set reply. All 35 automated protocol tests passed. Only a matching requested revision can be settled. A later edit needs a separate observation. Next candidate for backlog C is bounded reconciliation when the flag stays uncertain, including rate limits and a visible stop condition.

[D21 bounded flag checks](research/protocol-trials.md#d21--bounded-flag-reconciliation) covered throttling, cancellation and stopping for review after three inconclusive reads. All 39 automated protocol tests passed. Unknown writes stayed out of replay. Next candidate for backlog C is preserving the remaining read budget and server delay across simulated restart and lock/unlock.

[D22 reconciliation state](research/protocol-trials.md#d22--reconciliation-state-across-restart-and-lock) saves the queue, spent reads and remaining wait in one record before each read and after its outcome. Restart and lock/unlock reload it without refunding reads or shortening the server's wait. All 42 automated protocol tests passed. A cancelled read now counts as spent instead of stopping checks as in D21. Next candidate for backlog C is saving the Email/set claim with the first episode record before the write leaves the process, so a lock or crash mid-write cannot reload Ready intents and resend.

[D23 write claim](research/protocol-trials.md#d23--saving-the-flag-write-claim) saves the Email/set claim and the first episode record before the request leaves the process. A lock mid-write reloads Unknown intents, so the only next request is a read. All 44 automated protocol tests passed. Next candidate for backlog C is session limits that shrink across a restart: a smaller maxObjectsInGet currently stops checks with a misleading account-access message.

[D24 chunked rounds](research/protocol-trials.md#d24--chunked-flag-readback-rounds) splits flag readback into chunks of maxObjectsInGet. A round spends one read however many requests it takes. A chunk that is throttled or cancelled counts as read for its round, and the saved progress lets a restart or unlock resume the remaining chunks. A missing or zero limit stops with its own message. All 48 automated protocol tests passed. Next candidate for backlog C is throttle state shared across the account's request paths.

[D25 login-wide pause](research/protocol-trials.md#d25--one-pause-for-the-whole-login) sends every JMAP call and session rediscovery through one gate per login. A 429 or 503 on any of them holds back all of them, for every account on that login and across a restart. Refused writes stay Ready and waiting checks spend no read. All 53 automated protocol tests passed. An unreadable delay, including an HTTP date, stops the login with no way to resume. Next candidate for backlog C is therefore Retry-After dates, which need a parser and a rule for a wrong local clock.

[D26 Retry-After dates](research/protocol-trials.md#d26--retry-after-dates) measures a date from the response's own Date header, so the local clock is not used. httpdate 1.0.4 was approved for the protocol trials only. All 54 automated protocol tests passed. This closes D25's date gap, but a delay that is still unreadable, or readable and absurdly long, has no way to resume. That needs the user's decision before backlog C can fix the adapter contract's throttle rules.

## Build storage • 2026-12-22

Build output lives on the user's external disk through the local .cargo/config.toml, and `path:` flake references are banned ([rule](../AGENTS.md), [T25](logs/index.md)). The three workspaces share one target folder, so parallel Cargo builds wait for each other and `cargo clean` in one clears all. After a suspend on 2026-12-23 the disk came back as a new device, and the old mount only gave I/O errors. It has to be unmounted and mounted again, which needs the user's password. A separate worktree does not inherit the config unless it is copied there. The user declined the resume-rule trial that D26 suggests next.

## Adapter contract in the daemon • 2026-12-22

The user approved the [adapter contract](design/provider-interface.md), schema v5 and one login per account ([ADR-0009](decisions/ADR-0009-adapter-contract.md)), then a refused state with schema v6 ([ADR-0010](decisions/ADR-0010-refused-changes.md)). Storage ([T26](logs/index.md)) and the sync task with its trait ([T27](logs/index.md)) are done. Older synthetic profiles must be created again.

Next is step 3 of the [order of work](design/provider-interface.md#order-of-work): the JMAP adapter against the loopback scripts. It needs approval for jmap-client and httpdate in the daemon, which only the trials may use so far. The step's known limits are listed at the end of the contract. How an unreadable or very long server pause ends stays open.

30847bc and earlier are pushed.

## Loopback JMAP • 2026-12-22

4a7db49 was reviewed and pushed to origin/master. [Step 3](design/provider-interface.md#jmap-over-loopback) now runs in daemon tests. The adapter uses the HTTP and JSON libraries already in the protocol trials plus httpdate, all as dev-dependencies. [D28](research/protocol-trials.md#d28--jmap-in-the-daemon-tests) explains why the adapter does its own bounded reads. [T28](logs/index.md) covers verification. Run `cargo test -p aetherd --bin aetherd --locked --offline mailbox::tests::wire` in the existing Nix shell. No live account or credentials.

Next is [F step 4](design/provider-interface.md#submission-f-step-4). Review JMAP submission separately under ADR-0007. Check the pause before claiming any submission and require positive, specific evidence after a lost reply. IMAP follows. Before live use, review production HTTP, TLS and login choices, strict response decoding, oversized pages, and how to resume an unreadable pause. The current adapter only accepts a loopback port.

Review follow-up for the general driver before backlog I. A persistent `NotSent(Protocol)` or `NotSent(Expired)` can keep a queued write ahead of every pull. Neither is a post-send result in this adapter. A check that has started spends a read even on cancellation, as intended in D22. JMAP bounds a round and rejects stalled positions. A future IMAP adapter needs its own progress check because a split report may legitimately repeat the cursor.

## Loopback JMAP submission • 2026-12-22

[F step 4](design/submission.md#step-4--loopback-jmap-submission) is complete in daemon tests. [D29](research/protocol-trials.md#d29--jmap-submission) describes the wire decisions and [T29](logs/index.md) records the checks. The focused tests run with `cargo test -p aetherd --bin aetherd --locked --offline mailbox::tests::wire::submission` in the Nix shell. No new dependency, schema change or live JMAP account.

Sync and submission take turns behind one saved pause. A long sync can delay a send. After a lost receipt, only a matching final submission confirms acceptance. If a lock or crash cuts off the evidence check, the result stays unknown across restart. It never retries automatically. A failed move to Sent after acceptance still needs a user-visible repair path.

The [IMAP adapter](#loopback-imap--2026-12-22) followed. Both have TLS and a login since T33 and T34. Live tests remain open.

## Loopback IMAP • 2026-12-22

The last step of the [order of work](design/provider-interface.md#order-of-work) is done in daemon tests ([design](design/provider-interface.md#imap-over-loopback), [D30](research/protocol-trials.md#d30--imap-in-the-daemon-tests), [T30](logs/index.md)). imap-next 0.3.4 is still a dev-dependency, and approved for the installed daemon since [ADR-0011](decisions/ADR-0011-connections.md). Run `cargo test -p aetherd --bin aetherd --locked --offline mailbox::tests::imap` in the Nix shell.

The driver follow-up from the JMAP review is fixed: a queued write that ends in `NotSent(Protocol)` or `NotSent(Expired)` no longer holds up every pull.

Open, needing the user's decision:
- who owns the OAuth registration (backlog H)

The UI comparison (backlog G) depends on none of these. What is pushed is listed at the [start](#start-here).

## Connections to real servers • 2026-12-22

[ADR-0011](decisions/ADR-0011-connections.md) approves the [design](design/connections.md). All steps of its [order of work](design/connections.md#order-of-work) are done ([T31 to T35](logs/index.md)). For what comes next, see the [start](#start-here).

Good to know:
- A migration leaves `profile.vN.db`, with N the old version, beside the profile, with old passwords in it, for [7 days](design/migration-copy.md). [Going back](design/encrypted-storage.md#migration) sends, moves and deletes nothing by itself.
- A new profile is schema.sql and mail.sql. [migrate-v7.sql](../crates/storage/src/migrate-v7.sql), then migrate-v9.sql and mail.sql, must end with the same tables. Tests compare them, using the old schemas `schema-v6.sql` and `mail-v8.sql` in `crates/storage/tests`.
