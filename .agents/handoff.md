# Handoff • 2026-12-29

## Start here

**T84 • Rollout of T83 • 2026-12-29** — The launcher and the Gmail daemon use `/nix/store/l00bgp3gx498jf5504kj91j62jxfhy0m-aetherd` with the editor, dark mail and pictures. It started locked. `aether-t81` stays for going back. The user looked at real mails and found them good. Everything up to here is in `master` with pull request 5, which the user merged. No task is in progress. [Log](logs/index.md#t84--rollout-of-the-pictures)

**T83 • Pictures from the internet • 2026-12-29** — Built and tested on the branch `dark-mail`, package `aether-t83`. Opening a mail loads its pictures through the daemon, except invisible ones and those in spam. Dark bars stay dark, and attached pictures need no key any more. Rolled out with T84. [Log](logs/index.md#t83--pictures-from-the-internet) · [Design](design/remote-pictures.md#built)

**T82 • Rollout of T80 and T81 • 2026-12-29** — The launcher starts `/nix/store/6386jvhkv66qnqs3v5igmp51m07ax0db-aetherd` with the editor and dark mail from the next window on. The Gmail daemon is still the one of T77, unlocked, and needs no restart because only the window changed. `aether-t77` stays for going back. The user tried it with a real mail and missed its logo and icon, which led to T83. The user has not said yet how the editor feels. [Log](logs/index.md#t82--rollout-of-the-editor-and-dark-mail)

**T81 • Dark mail • 2026-12-29** — Built and tested on the branch `dark-mail`, which contains `external-editor` (T80). Designed mail is darkened, `b` shows its original colours, and nothing is white on white any more. The package `aether-t81` has both, rolled out with T82. [Log](logs/index.md#t81--dark-mail) · [Design](design/dark-mail.md#built)

**T80 • An external editor • 2026-12-29** — `Ctrl+E` opens the text of a draft in Neovim or another editor. Rolled out with T82. [Log](logs/index.md#t80--an-external-editor) · [Design](design/external-editor.md#built)

**T79 • Two proposals and the last checks at Gmail • 2026-12-29** — No task is in progress. The checks passed: opening a file and moving a mail during a look, and Wi-Fi that goes off while Aether only waits. The mails of the trial are deleted. The user then approved the [external editor](design/external-editor.md), which is built (T80). **Open:** the [calendar](design/calendar.md) is proposed and not approved, with questions at its end. [Log](logs/index.md#t79--two-proposals-and-the-last-checks-at-gmail) · [Numbers](research/protocol-trials.md#d59--opening-moving-and-a-lost-network-at-gmail)

**T78 • Rollout of T77 • 2026-12-29** — The launcher and the Gmail daemon use `/nix/store/627il8gz9g2ry1z8nw0917zf7fbwgd96-aetherd` with [ADR-0030](decisions/ADR-0030-folder-turns.md): what the user waits for goes before the rest of a look or a scan. The test at Gmail passed. `aether-t74` stays for going back. The mail of the trial is deleted. Everything up to here is in `master` with pull request 4, merged as the user asked, after all 263 enabled tests had passed once more on its last commit. [Log](logs/index.md#t78--rollout-of-t77-and-the-star-at-gmail) · [Numbers](research/protocol-trials.md#d58--a-star-in-the-middle-of-an-ordinary-look-at-gmail)

**T77 • Folders that take turns • 2026-12-29** — Built, tested and passed at a local Dovecot: a star during the scan of 20,000 mails was at the server after 0.1 s instead of 10.6 s. The scripts are in `.cargo/webkit-update/trials/turns`. [Log](logs/index.md#t77--folders-that-take-turns) · [Numbers](research/protocol-trials.md#d57--20000-mails-at-dovecot-with-a-user-who-does-not-wait)

**T76 • Suspend check at Gmail • 2026-12-29** — The check passed: Aether was locked after waking, and a star set right before the suspend was at Gmail about 10 s after the unlock. The mail of the trial is deleted. [Times](research/protocol-trials.md#d56--a-star-right-before-a-suspend-at-gmail) · [Log](logs/index.md#t76--suspend-check-at-gmail)

**T75 • Rollout of T74 • 2026-12-29** — The launcher and the Gmail daemon got `/nix/store/42sil4wwkbn63zgn9ll7bg3d07bmps7n-aetherd` with the limit of 60 seconds on silence ([T74](logs/index.md#t74--a-limit-on-silence-in-a-call)). The trial at Gmail passed: the star came 27 s after the reconnect. `aether-t72` stays for going back. The mails of the trial are deleted. Everything up to here is in `master` with pull request 3. [Rollout](logs/index.md#t75--rollout-of-t74-and-the-check-at-gmail) · [Times](research/protocol-trials.md#d55--the-same-with-a-limit-on-silence)

**The build disk • 2026-12-29** — It is back at the path of `.cargo/config.toml`, and the tests in `tests/daemon.rs` pass there. `udisksctl unmount -b` before a suspend and `udisksctl mount -b` after it keep it whole ([T76](logs/index.md#t76--suspend-check-at-gmail)). Otherwise a suspend can break it again: the disk returns as a new device, the dead mount keeps the old name, and the new one gets a `1` at the end. The user then runs `sudo umount` on the old path, and `udisksctl unmount -b` and `udisksctl mount -b` with the new device. [How it showed](logs/index.md#t74--a-limit-on-silence-in-a-call)

**T73 • Reconnect check at Gmail • 2026-12-29** — Partly failed. A star set without a network reached Gmail and nothing was lost, but only minutes after the reconnect, and Aether showed "up to date" while Wi-Fi was off. The likely cause is a server call that may stay silent for 5 minutes, which T74 limits. [Times and cause](research/protocol-trials.md#d54--a-star-without-a-network-at-gmail) · [Log](logs/index.md#t73--reconnect-check-at-gmail)

**T72 • Full-scan queue delay • 2026-12-28** — The user requested the update. The launcher and Gmail daemon now use `/nix/store/bbqfdzirdwn0w39gfl3c8pj3d3yy44xf-aetherd`. The old daemon shut down gracefully. T72 restarted locked and registered with logind. The next unlock uses the existing Gmail trial profile. The `aether-t71` link remains available for rollback. The other two timing-sensitive tests from T61 remain separate. [Checks and rollout](logs/index.md#t72--resume-queued-changes-after-a-full-scan)

**T71 • Composer file picker and HTML canvas • 2026-12-27** — **Attach** and `Ctrl+O` open a local picker, typed-path validation holds Send, and the default HTML canvas follows the window theme. The launcher previously used `aether-t71` at `/nix/store/5bk5cvp1mhrjarlxycni25nyw3jf2mdn-aetherd`. The packaged window was tested through the launcher script with a T67 daemon and synthetic mail. The picker works in that pairing. The `nicer-window` branch carries T66, T67, T70 and T71. [Checks and image investigation](logs/index.md#t71--composer-file-picker-and-html-canvas)

**T70 • Attached images • 2026-12-27** — The user approved [ADR-0029](decisions/ADR-0029-attached-images.md). The reader has **Show attached images** under More actions and `Shift+V`. The [Nix checks and packaged dwl tests with Dovecot and Stalwart](logs/index.md#t70--show-attached-images) passed. The implementation uses the ordinary offline renderer and a temporary image stylesheet. The verified package is `/nix/store/mx4fax0xp82xk8cqxaaj6izb5mgv4dd4-aetherd`. Use its window and daemon together. No launcher change, live Gmail test, or commit.

**T68 • Daily-use follow-up • 2026-12-27** — The user spent one day using Aether and found one short plain-text send without attachments in Gmail Spam. Gmail reported automatic detection. The user later reported one follow-up send that avoided Spam. A live comparison with Gmail web remains open. It was blocked because the approved helper requires one account and the trial profile had two. Since 2026-12-29 the profile has only the first one. T70 addresses the reproduced inline-image issue. The running daemon supplied the newer metadata, which ruled out the T65 compatibility gap for that session. [SMTP and image investigation](logs/index.md#t68--daily-use-follow-up-spam-placement-and-message-images)

**T67 • First tile on dwl** — The window now sets up the start page before GTK measures it. Verified the fix with the packaged window on isolated dwl. The package remains at `aether-t67` and its predecessor at `aether-t66`. This UI fix works with the running daemon. [Verification log](logs/index.md)

**T66 • GTK redesign** — The user approved the mockups, implementation and optional local metadata compatible with T65. Each account now opens its inbox in one click. Ctrl+0/1/2 switch between All inboxes and the first two accounts. [Mockups](design/mail-preview.html) · [Window design](design/user-interface.md#the-look) · [Test log](logs/index.md)

**Previous T66 rollout** — `.cargo/gmail-trial/aether` previously pointed at the same package as `aether-t66`. The running T65 daemon was left alone. Close the window, run `.cargo/gmail-trial/gmail.sh stop` and reopen from the launcher to enable unread totals and attachment marks. To roll back, point `aether` at the package behind `aether-t65` and repeat the restart. No profile migration. Both Gmail accounts were synced before T66. Only synthetic profiles were used for T66 checks.

**The launcher of the user** has an entry of its own in `~/.local/share/applications`, with the icon in `~/.local/share/icons`. It runs `.cargo/gmail-trial/gmail.sh open`, which starts the daemon of the Gmail trial if needed and then the window. Remove both if Aether is ever installed as a package.

**In `master`:** everything up to T84, with pull requests 1 to 3 from `nicer-window`, 4 from `folder-turns` and 5 from `dark-mail`. The notes of T76 were pushed straight to it, as the user asked. Ask before the next push. These branches are deleted, here and on GitHub, as the user asked. The local branch `new-mail` has the same six commits as they were before their messages were shortened. It can go when the user says so.

**Checked on the laptop** after that: `nix flake check` and the real window at local servers ([T62](logs/index.md)). Three tests that depend on timing [can fail](logs/index.md), also without this work. They passed here.

**Done before that:** new mail without the wait, all four steps ([T61](logs/index.md), [ADR-0027](decisions/ADR-0027-new-mail.md)). Before that, writing mail, all five steps ([T60](logs/index.md), [ADR-0026](decisions/ADR-0026-writing-mail.md), [design](design/writing-mail.md#built)). Before that, accounts can be added and removed in the window ([T59](logs/index.md), [ADR-0025](decisions/ADR-0025-accounts-in-the-window.md), [design](design/accounts-in-the-window.md)). The user approved the plan for it. Everything in the window works with the [mouse](design/user-interface.md#the-mouse) ([T58](logs/index.md)). The user has not said yet how that feels. If a click seems slow, the likely reason is `TWICE` in `window.rs`, which ignores clicks for 0.4 s after another page came.

`.cargo/gmail-trial/gmail.sh` starts what `.cargo/gmail-trial/aether` links to. An agent adds no real account without the user's approval ([ADR-0024](decisions/ADR-0024-first-hosted-account.md)). With the second account of the user an agent tries nothing: `try.py` is only for the first.

**The first Gmail account may be used for sending, moving and deleting too** ([ADR-0024](decisions/ADR-0024-first-hosted-account.md#changed-on-2026-12-26-the-same-account-for-changes-too)), but only with mails that the trial sent itself. `.cargo/gmail-trial/try.py` does that and refuses every other mail. `aether-t63` there links to the build of 46606c7, and `aether-t59` to the one before. The first unlock with it turns the profile into v10. The old one stays for 7 days as `profile.v9.db`.

**The Gmail trial** went well but for one fault ([D53](research/protocol-trials.md#d53--changes-and-sending-at-gmail), [T63](logs/index.md)): the files of a mail longer than 256 KiB could not be listed. 46606c7 corrects that, and the same file then came back unchanged from Gmail.

**Extended Gmail validation** — The user completed a day of use. The check with a star without a network found a fault (T73) and passed with its fix (T75). `try.py offline` repeats it and turns Wi-Fi off for 2 minutes, so ask first. A suspend passed too (T76). Wi-Fi that goes off while Aether is idle passed (T79). Still to be checked: incoming mail after several hours of `IDLE`, and a full scan. The T68 report above covers the observed Spam placement.

**Other decisions that wait for the user.** Do not start them unasked:
- the calendar ([proposed](design/calendar.md)). The user answered its questions on 2026-12-30: it is at Google, both packages may be added, every program may read it, and reminders while locked say only the time. The yes to build is missing
- `All Mail` at Gmail, which brings every mail twice. The advice was to leave it for now
- WebKitGTK 2.54.6 ([below](#webkit-is-compiled-here)). The advice was to wait for nixpkgs
- who owns the OAuth registration. The user asked about signing in with Google and took an app password for now, because Aether is still in alpha. A plan was offered and not asked for. New since [V5](research/providers.md#v5--first-account-and-oauth--2026-12-24): one registration "In production" could serve both accounts, and Google [says](https://developers.google.com/identity/protocols/oauth2) that this ends the limit of 7 days. Nothing found confirms it for full Gmail access without a review

**With the user's computer:**
- The Gmail daemon and its window are the user's. Do not stop them. Do not open windows on the user's screen, the trials have an invisible one.
- The buttons act on the real Gmail account. An agent changes mail there only with `try.py`, never through the window.

**Trials of the window:** `.cargo/webkit-update/trials/window.sh save|mouse|twice` takes under a minute each, `trials/accounts/run.sh first.sh|second.sh|third.sh` tries the accounts with local servers in one to two minutes each, two at once, `trials/writing/both.sh drafts.sh hard.sh` (also `more`, `attach`, `drag`, `broken`, `gone`, `jmap`) tries writing in the same way, `trials/writing/sure-run.sh smtp-before smtp-after` and then `smtp-copy jmap` break the sending at every point in 40 seconds each, `trials/writing/upgrade-run.sh` opens a v9 profile with the new build, `trials/writing/both.sh newmail.sh`, and then `newmail-jmap-changes.sh newmail-jmap-idle.sh`, watch mail arrive, and `trials/tests.sh` runs all tests in parts in 3 minutes. `trials/look.sh` takes pictures of every page in 90 seconds, and `trials/order.py` measures sorting. Of the older ones only `window.sh mouse`, `drafts.sh` and `first.sh` were changed for the new window. `window.sh save|twice`, the accounts and the rest of `writing` still look for old buttons or sentences. `trials/accounts/run.sh gmail.sh` tries the form with a Gmail address, without a network. `odd-pass.sh` there needs `PASSPHRASE` and tries that passphrase. Run no build beside a trial, because the trials type at a fixed speed. The README in that local folder explains them. With `BIN` set to the `bin` folder of the package that `nix flake check` built, the trials of the window need neither Cargo nor the external disk. `nix flake check` takes about 20 minutes on this laptop.

## WebKit is compiled here

The pinned nixpkgs has WebKitGTK 2.54.3 with known holes ([why it matters](design/connections.md#still-open-before-a-real-account)). The change to 2.54.5 waits in [nixpkgs 596781](https://github.com/NixOS/nixpkgs/pull/596781), so `flake.nix` makes the same change, without the debug information. It uses the package of nixpkgs again as soon as that has 2.54.5 or newer. The window was tried with it ([T56](logs/index.md)).

**Do not cause a second build.** Any change to the WebKit part of `flake.nix`, or a new nixpkgs without 2.54.5, compiles for 4 hours again. Check first with `nix build --no-link --dry-run .#devShells.x86_64-linux.default`: no `webkitgtk` may be in the list. A link in `.cargo/webkit-update/` protects the build from the weekly clean-up. That folder is local and also has the trial scripts, with a README.

**For the user to decide:** 2.54.6 appeared on 2026-12-23. Its notes name several crashes, and no advisory. Taking it means another 4 hours, or waiting for nixpkgs.

**With every new WebKit,** also one from nixpkgs, repeat the [trial of dark mail](design/dark-mail.md#built). The filter it uses is not documented.

## State

**What the daemon does now:** `aetherd serve` contacts no IMAP or JMAP server. `aetherd serve --sync` syncs the stored accounts, for test accounts only ([why](design/connections.md#accounts-in-a-session)). To try it by hand with a test certificate, set `SSL_CERT_FILE` for the daemon ([D34](research/protocol-trials.md#d34--the-daemon-against-dovecot-and-stalwart)).

**Locking with the desktop session** is done ([ADR-0016](decisions/ADR-0016-session-lock.md), [T42](logs/index.md)). `aetherd unlock` now needs logind on the system bus. The tests use a private bus and an invented logind, set through `DBUS_SYSTEM_BUS_ADDRESS`.

**Next:**
1. The window. GTK4 is approved ([ADR-0017](decisions/ADR-0017-user-interface.md)). [How it reads mail from the daemon](design/reading-mail.md) is approved too ([ADR-0018](decisions/ADR-0018-reading-mail.md)). Both are built as far as the list and plain text ([T43 and T44](logs/index.md)). The program is `aether` ([what it does](design/user-interface.md#what-is-built), [how to try it](../README.md#try-the-window)). Marking as read and starring are done too ([ADR-0019](decisions/ADR-0019-changing-flags.md), [T45](logs/index.md)). So are archiving and deleting ([ADR-0020](decisions/ADR-0020-moving-mail.md), [T46](logs/index.md), [design](design/moving-mail.md#built)). Choosing a mailbox, the way back from the trash and the archive, and deleting for good are done as well ([ADR-0021](decisions/ADR-0021-deleting-for-good.md), [T47 to T49](logs/index.md), [design](design/deleting-for-good.md#built)). The text of a message is approved ([ADR-0022](decisions/ADR-0022-message-text.md), [design with the order of work](design/message-text.md#order-of-work)) and its first step is built ([T50](logs/index.md)): IMAP mail has sender, readable subject and time. The second is built too ([T51](logs/index.md)): schema v9 has a table for fetched texts and lists what is missing. The third fetches and reads them ([T52](logs/index.md)). The fourth shows what is missing and lists attachments, and an opened message comes first ([T53](logs/index.md)). The fifth, a check with damaged mail and broken connections, is done too ([T54](logs/index.md)). HTML mail is shown with WebKitGTK ([T55](logs/index.md), [design](design/user-interface.md#html-mail)). Attachments can be saved ([T57](logs/index.md)), the mouse can do what the keys can ([T58](logs/index.md)), and accounts can be added and removed ([T59](logs/index.md)). What comes next is the user's choice ([above](#start-here)).
2. **The trial with Gmail** ([ADR-0024](decisions/ADR-0024-first-hosted-account.md)). The first sync worked ([D49](research/protocol-trials.md#d49--the-first-sync-with-gmail)). **The account has real mail:** an agent changes only mails that the trial sent itself, and looks only at those, counts and errors. Open:
   - The user compares the list and some mails with Gmail's website.
   - The user decides about `All Mail`, which brings every mail twice. Leaving it out hides mail that was archived on the website.
   - `.cargo/gmail-trial/gmail.sh` (local) starts and stops it. Never ask for its passwords. It uses the build that `.cargo/gmail-trial/aether` links to. After a change: `nix-store --realise PACKAGE --add-root .cargo/gmail-trial/aether`, with the old link removed first.

Do not lock the user's screen or suspend the laptop without asking.

The next migration has to treat its copy like [this one](design/migration-copy.md).

A scratch copy of the tree that uses the same `.cargo/config.toml` builds to the same file names as the repository. Touch the sources afterwards, or cargo may run the program from the copy.

**Without the window,** for example in a cloud session: `--workspace --exclude aether-window` for clippy and the tests, with cargo, SQLCipher, D-Bus and pkg-config from the pinned nixpkgs and a build folder outside the repository. Run the tests as an ordinary user. As root `lock_disconnect_retry_and_restart` fails.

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

Page caps (125 changes or 1 MiB) are a written contract only. Never use real mailboxes or credentials, except the account of [ADR-0024](decisions/ADR-0024-first-hosted-account.md). Keep all untracked sources.

## Accounts • 2026-12-22

Backlog H is done for password accounts ([ADR-0008](decisions/ADR-0008-account-passwords.md), [T24](logs/index.md)). Passwords are in the encrypted profile, schema v4, and `aetherd account` edits them while Aether is locked ([commands](design/ipc.md)). At unlock the daemon builds one SMTP transport per account, and connects only when that account has queued mail. No command queues mail yet, so it still sends nothing.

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
