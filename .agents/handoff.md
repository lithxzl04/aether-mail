# Handoff • 2026-12-30

## Start here

**[T89](logs/index.md#t89--a-clearer-window) updates the GTK window in source only.** The installed launcher and daemon remain at T86. The table below records the earlier rollout. The new inbox fits about three fewer rows at 1366×768. Use current widget positions for pointer trials. The shortcut map is unchanged. Verification covered 300 tests across split runs with one ignored. No push or rollout.

**[T90](logs/index.md#t90--an-audit-and-its-first-fixes) fixes three problems that an audit found,** also in source only. The most important one: an undo at the last moment was confirmed, and the mail was deleted for good all the same. [T91](logs/index.md#t91--the-rest-of-the-audit) fixes the other three. The next rollout needs the daemon and the window. The profile stays v11.

**The calendar is rolled out, and no real calendar was tried yet** ([T88](logs/index.md#t88--rollout-of-the-calendar)). Steps 1 and 2 were built in a cloud session on the branch `calendar` ([ADR-0034](decisions/ADR-0034-calendar.md), [T85](logs/index.md#t85--events-and-their-dates), [T86](logs/index.md#t86--calendars-from-a-link)). It is in `master` with pull request 6, merged as the user asked. The user wants to add their calendar later. [What was checked and what is left](#the-calendar-on-the-laptop). What else waits is [below](#what-waits-for-the-user).

|What|State|
|---|---|
|The user's Aether|launcher and Gmail daemon run `aether-t86` (`/nix/store/0nsnagg8c68d5114vh68y82kgyyr1pzp-aetherd`) since [T88](logs/index.md#t88--rollout-of-the-calendar). `aether-t83` is for going back, but only with the copy of the profile. The profile is v11|
|New in it|the [external editor](design/external-editor.md#built) (`Ctrl+E`), [dark mail](design/dark-mail.md#built) (`b` for the original colours) and [pictures from the internet](design/remote-pictures.md#built). The user looked at real mails and found them good|
|`master`|everything up to T88, with pull request 6. The note about that merge is committed here and **not pushed**. Ask before the next push|
|Tests|299 passed, one ignored, on the laptop [in one run](logs/index.md#t87--the-calendar-on-the-laptop). `nix build` takes about half an hour with them|

**What an agent should know first:**

- **Opening a mail tells its sender** since T83, by the user's decision ([ADR-0033](decisions/ADR-0033-remote-pictures.md)). So an agent never opens a mail of the user in the window, and tries pictures only with invented mails.
- **The Gmail account has real mail.** The rules are [below](#the-gmail-account).
- **A weak spot to expect:** dark logos without a background are hard to see on darkened mail. The user was told and may send a picture of one.
- **Not heard yet from the user:** how the editor and the [mouse](design/user-interface.md#the-mouse) feel. If a click seems slow, the likely reason is `TWICE` in `window.rs`, which ignores clicks for 0.4 s after another page came.

### The calendar on the laptop

Checked and passed, with invented calendars ([T87](logs/index.md#t87--the-calendar-on-the-laptop)). The package is `aether-t86`, and the user's Aether runs it since T88. Left is the user's own calendar. [How to go back](logs/index.md#t88--rollout-of-the-calendar). The user enters the link in Aether and never in a chat. An agent looks at the state and the number of events only, never at a title, and never prints the link. Then [what was not known](design/calendar.md#not-known) can be answered: how large and how fresh Google's link is. If the window says that it has more than 4 MB, `LARGEST` in [calendar.rs](../crates/daemon/src/calendar.rs) of the daemon is the number to raise, with the user's yes.

The profile is v11 since 2026-12-30, and `aether-t83` refuses it. Going back needs `profile.v10.db`, which is kept for 7 days, in the place of `profile.db` and loses what came after. **Next** in the recommended order is step 5, the week view and reminders. It is not approved.

### What waits for the user

Do not start these unasked:

- **The next steps of the calendar.** Steps 3 to 7 of the [plan](design/calendar.md) are not approved. The user's [answers](design/calendar.md#answers) hold: it is at Google, `roxmltree` may be added when CalDAV needs it, and reminders while locked say only the time.
- **`All Mail` at Gmail,** which brings every mail twice. Leaving it out hides mail that was archived on the website. The advice was to leave it for now.
- **WebKitGTK 2.54.6** ([below](#webkit-is-compiled-here)). The advice was to wait for nixpkgs.
- **Who owns the OAuth registration.** The user took an app password, because Aether is still in alpha. The calendar needs an answer before it can write at Google. New since [V5](research/providers.md#v5--first-account-and-oauth--2026-12-24): one registration "In production" could serve both accounts, and Google [says](https://developers.google.com/identity/protocols/oauth2) that this ends the limit of 7 days. Nothing found confirms it for full Gmail access without a review.
- **A switch for pictures,** or a choice for each sender. Both need a place for settings, which Aether does not have.
- **The local branch `new-mail`** has six commits that are in `master` with shorter messages. It can go when the user says so.

### What was never checked

- **At Gmail:** new mail after several hours of `IDLE`, a full scan, and why one short mail landed in Spam ([T68](logs/index.md#t68--daily-use-follow-up-spam-placement-and-message-images)). A later one did not. The comparison with Gmail's website was blocked by a second account in the profile, which is gone since 2026-12-29.
- **Calendars:** a real link.
- **Everywhere:** a screen reader (Orca), JMAP at a real server, very large or animated pictures, and terminals other than `foot` and `kitty` for the editor.

### The Gmail account

- An agent looks only at counts, errors and mails that the trial sent itself, and changes only those, with `.cargo/gmail-trial/try.py` and never through the window ([ADR-0024](decisions/ADR-0024-first-hosted-account.md#changed-on-2026-12-26-the-same-account-for-changes-too)). With the second account of the user it tries nothing, and it adds no real account without approval.
- Deleting its mails for good needs the user's yes each time. `try.py offline` turns Wi-Fi off for 2 minutes, so ask first.
- Never ask for the passwords, and never write the address down.

### The user's computer

- **The daemon and its window are the user's.** Stop them only for a rollout that the user asked for. Open no window on the user's screen, the trials have an invisible one. Do not lock the screen or suspend the laptop without asking.
- **The launcher** has an entry of its own in `~/.local/share/applications`, with the icon in `~/.local/share/icons`. It runs `.cargo/gmail-trial/gmail.sh open`, which starts what `.cargo/gmail-trial/aether` links to. Remove both if Aether is ever installed as a package.
- **A rollout,** as in T84: `nix build -o .cargo/gmail-trial/aether-tNN .#default`, check that the outbox is empty and no draft is in an editor, `aetherd stop`, point `aether` at the new package with `ln -sfn`, and start the daemon as `daemon()` in `gmail.sh` does. The user unlocks. If only the window changed, the link is enough. Going back is the same with the older link, as long as the profile keeps its version.
- **The build disk** has to be at the path of `.cargo/config.toml`. If it is missing, stop and ask. `udisksctl unmount -b` before a suspend and `udisksctl mount -b` after it keep it whole ([T76](logs/index.md#t76--suspend-check-at-gmail)). Otherwise a suspend can break it again: the disk returns as a new device, the dead mount keeps the old name, and the new one gets a `1` at the end. The user then runs `sudo umount` on the old path, and `udisksctl unmount -b` and `udisksctl mount -b` with the new device. [How it showed](logs/index.md#t74--a-limit-on-silence-in-a-call)

### The last tasks

|Task|What|
|---|---|
|[T85](logs/index.md#t85--events-and-their-dates), [T86](logs/index.md#t86--calendars-from-a-link)|A calendar that can be read, built in the cloud|
|[T84](logs/index.md#t84--rollout-of-the-pictures)|Rollout of T83|
|[T83](logs/index.md#t83--pictures-from-the-internet)|Pictures from the internet and attached ones, and dark bars that stay dark|
|[T82](logs/index.md#t82--rollout-of-the-editor-and-dark-mail)|Rollout of T80 and T81|
|[T81](logs/index.md#t81--dark-mail)|Dark mail. Nothing is white on white any more|
|[T80](logs/index.md#t80--an-external-editor)|An external editor|
|[T79](logs/index.md#t79--two-proposals-and-the-last-checks-at-gmail)|The calendar and editor proposals, and checks at Gmail|
|[T77](logs/index.md#t77--folders-that-take-turns), [T78](logs/index.md#t78--rollout-of-t77-and-the-star-at-gmail)|What the user waits for goes before the rest of a scan|
|[T73](logs/index.md#t73--reconnect-check-at-gmail) to [T76](logs/index.md#t76--suspend-check-at-gmail)|A lost network and a suspend at Gmail, and a limit of 60 seconds on silence|
|[T70](logs/index.md#t70--show-attached-images) to [T72](logs/index.md#t72--resume-queued-changes-after-a-full-scan)|Attached pictures, the file picker, changes that wait during a full scan|
|[T58 to T67](logs/index.md)|The mouse, accounts in the window, writing mail, new mail without the wait, the first real account, and the present look|

Three tests that depend on timing [can fail](logs/index.md) on a busy computer. In the cloud `what_the_editor_saves_comes_back` in the window failed in about half of the runs with the other tests of the window, and never by itself, on code that was not changed. The likely reason: it writes twice within one tick of the clock, and the second time is not seen.

### Trials of the window

**The newest,** each about a minute, with invented mails and local servers, and usable with a finished package: `trials/calendar/window.sh NAME APP DAEMON OLD-DAEMON look|hard`, `trials/pictures/window.sh NAME APP DAEMON look|hard|stop`, `trials/dark/window.sh NAME APP look|time|hard` (with `DAEMON=` for another daemon) and `trials/editor/run.sh NAME EDITOR TERMINAL`. `PART=pics` of the dark trial still presses the old key `Shift+V`, and the pictures trial covers that now. In `stop` the last check fails, because it types before **Try again** was pressed.

**The older ones:** `.cargo/webkit-update/trials/window.sh save|mouse|twice` takes under a minute each, `trials/accounts/run.sh first.sh|second.sh|third.sh` tries the accounts with local servers in one to two minutes each, two at once, `trials/writing/both.sh drafts.sh hard.sh` (also `more`, `attach`, `drag`, `broken`, `gone`, `jmap`) tries writing in the same way, `trials/writing/sure-run.sh smtp-before smtp-after` and then `smtp-copy jmap` break the sending at every point in 40 seconds each, `trials/writing/upgrade-run.sh` opens a v9 profile with the new build, `trials/writing/both.sh newmail.sh`, and then `newmail-jmap-changes.sh newmail-jmap-idle.sh`, watch mail arrive, and `trials/tests.sh` runs all tests in parts in 3 minutes. `trials/look.sh` takes pictures of every page in 90 seconds, and `trials/order.py` measures sorting. Of the older ones only `window.sh mouse`, `drafts.sh` and `first.sh` were changed for the new window. `window.sh save|twice`, the accounts and the rest of `writing` still look for old buttons or sentences. `trials/accounts/run.sh gmail.sh` tries the form with a Gmail address, without a network. `odd-pass.sh` there needs `PASSPHRASE` and tries that passphrase. Run no build beside a trial, because the trials type at a fixed speed. The README in that local folder explains them. With `BIN` set to the `bin` folder of the package that `nix flake check` built, the trials of the window need neither Cargo nor the external disk. `nix flake check` takes about 20 minutes on this laptop.

## WebKit is compiled here

The pinned nixpkgs has WebKitGTK 2.54.3 with known holes ([why it matters](design/connections.md#still-open-before-a-real-account)). The change to 2.54.5 waits in [nixpkgs 596781](https://github.com/NixOS/nixpkgs/pull/596781), so `flake.nix` makes the same change, without the debug information. It uses the package of nixpkgs again as soon as that has 2.54.5 or newer. The window was tried with it ([T56](logs/index.md)).

**Do not cause a second build.** Any change to the WebKit part of `flake.nix`, or a new nixpkgs without 2.54.5, compiles for 4 hours again. Check first with `nix build --no-link --dry-run .#devShells.x86_64-linux.default`: no `webkitgtk` may be in the list. A link in `.cargo/webkit-update/` protects the build from the weekly clean-up. That folder is local and also has the trial scripts, with a README.

**For the user to decide:** 2.54.6 appeared on 2026-12-23. Its notes name several crashes, and no advisory. Taking it means another 4 hours, or waiting for nixpkgs.

**With every new WebKit,** also one from nixpkgs, repeat the trials of [dark mail](design/dark-mail.md#built) and [pictures](design/remote-pictures.md#built). The filter for the colours is not documented.

## State

The sections from here on are older. Each says what was true on its date.

**What the daemon does now:** `aetherd serve` contacts no IMAP or JMAP server. `aetherd serve --sync` syncs the stored accounts, for test accounts only ([why](design/connections.md#accounts-in-a-session)). To try it by hand with a test certificate, set `SSL_CERT_FILE` for the daemon ([D34](research/protocol-trials.md#d34--the-daemon-against-dovecot-and-stalwart)).

**Locking with the desktop session** is done ([ADR-0016](decisions/ADR-0016-session-lock.md), [T42](logs/index.md)). `aetherd unlock` now needs logind on the system bus. The tests use a private bus and an invented logind, set through `DBUS_SYSTEM_BUS_ADDRESS`.

**How it came to this:**
1. The window. GTK4 is approved ([ADR-0017](decisions/ADR-0017-user-interface.md)). [How it reads mail from the daemon](design/reading-mail.md) is approved too ([ADR-0018](decisions/ADR-0018-reading-mail.md)). Both are built as far as the list and plain text ([T43 and T44](logs/index.md)). The program is `aether` ([what it does](design/user-interface.md#what-is-built), [how to try it](../README.md#try-the-window)). Marking as read and starring are done too ([ADR-0019](decisions/ADR-0019-changing-flags.md), [T45](logs/index.md)). So are archiving and deleting ([ADR-0020](decisions/ADR-0020-moving-mail.md), [T46](logs/index.md), [design](design/moving-mail.md#built)). Choosing a mailbox, the way back from the trash and the archive, and deleting for good are done as well ([ADR-0021](decisions/ADR-0021-deleting-for-good.md), [T47 to T49](logs/index.md), [design](design/deleting-for-good.md#built)). The text of a message is approved ([ADR-0022](decisions/ADR-0022-message-text.md), [design with the order of work](design/message-text.md#order-of-work)) and its first step is built ([T50](logs/index.md)): IMAP mail has sender, readable subject and time. The second is built too ([T51](logs/index.md)): schema v9 has a table for fetched texts and lists what is missing. The third fetches and reads them ([T52](logs/index.md)). The fourth shows what is missing and lists attachments, and an opened message comes first ([T53](logs/index.md)). The fifth, a check with damaged mail and broken connections, is done too ([T54](logs/index.md)). HTML mail is shown with WebKitGTK ([T55](logs/index.md), [design](design/user-interface.md#html-mail)). Attachments can be saved ([T57](logs/index.md)), the mouse can do what the keys can ([T58](logs/index.md)), and accounts can be added and removed ([T59](logs/index.md)). What came later stands [above](#the-last-tasks).
2. **The trial with Gmail** ([ADR-0024](decisions/ADR-0024-first-hosted-account.md)). The first sync worked ([D49](research/protocol-trials.md#d49--the-first-sync-with-gmail)), and so did changes, sending, a lost network and a suspend ([D53 to D59](research/protocol-trials.md)). What is open stands [above](#what-was-never-checked).

The next migration has to treat its copy like [this one](design/migration-copy.md).

A scratch copy of the tree that uses the same `.cargo/config.toml` builds to the same file names as the repository. Touch the sources afterwards, or cargo may run the program from the copy.

**Without the window,** for example in a cloud session: `--workspace --exclude aether-window` for clippy and the tests, with cargo, SQLCipher, D-Bus and pkg-config from the pinned nixpkgs and a build folder outside the repository. Run the tests as an ordinary user. As root `lock_disconnect_retry_and_restart` fails. In [T85](logs/index.md#t85--events-and-their-dates) the window could be compiled and tried there too: a `mkShell` with the packages of `flake.nix`, but with `pkgs.webkitgtk_6_0` as it is, comes ready-made from cache.nixos.org (3.4 GB). `--dry-run` shows whether that is still so.

When checking with Nix, confirm that the log is new and that the built source equals the tree. In steps 2 and 4 an old log looked like a new one, because zsh does not overwrite files with `>`.

[ADR-0005](decisions/ADR-0005-lock-and-cancellation.md) is complete: Tokio network tasks, `lock.sock`, a lock that cancels an unlock in progress, and a lock that interrupts a running storage transaction ([T13](logs/index.md)).

## W9 implemented • 2026-12-22

Schema v2 publishes a rescan by moving the scope's visible generation, and the daemon writer removes replaced rows in 25-row turns between events ([T17](logs/index.md), [design](design/inventory-replacement.md#t17-implementation--2026-12-22)). v1 profiles are refused, by the user's exception to ADR-0003. Known limits: rows of an abandoned scan wait for the next publication, there is no staging growth cap, a cleanup turn can still take over a second when it pays for an FTS5 merge or WAL checkpoint (T16), and status latency under contention is unmeasured. Adapters must put the protocol epoch in remote IDs.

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

Page caps (125 changes or 1 MiB) are a written contract only. Never use real mailboxes or credentials, except the account of [ADR-0024](decisions/ADR-0024-first-hosted-account.md). Keep all untracked sources.

## Accounts • 2026-12-22

Backlog H is done for password accounts ([ADR-0008](decisions/ADR-0008-account-passwords.md), [T24](logs/index.md)). Passwords are in the encrypted profile, schema v4, and `aetherd account` edits them while Aether is locked ([commands](design/ipc.md)). At unlock the daemon builds one SMTP transport per account, and connects only when that account has queued mail. Since T60 the window writes and sends mail.

Open:
- OAuth accounts need the user to decide who owns the OAuth registration ([question 3](architecture.md)).
- A wrong password for sending shows only when mail is due. The one for reading shows on the page with the accounts, with `serve --sync` ([T59](logs/index.md)).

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

Sync and submission take turns behind one saved pause. During a scan one message is sent between two pages. After a lost receipt, only a matching final submission confirms acceptance. If a lock or crash cuts off the evidence check, the result stays unknown across restart. It never retries automatically. A failed move to Sent after acceptance still needs a user-visible repair path.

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
