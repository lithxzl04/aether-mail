# 2026-12-22 • lock is fast, inventory replacement is fast, the outbox runs in the daemon

[ADR-0005](decisions/ADR-0005-lock-and-cancellation.md) is complete and verified in [T12 and T13](logs/index.md). W1–6 are fixed. No host service, live mail, GUI or automatic lock, and no command queues mail yet, so the daemon sends nothing.

[W9](design/inventory-replacement.md) is fixed in schema v2 ([T17](logs/index.md)): replacing 10,000 indexed messages takes 1.9 ms instead of 28.6 s, and cleanup runs in lock-interruptible turns. v1 profiles are refused. Core dumps are off ([T15](logs/index.md)). The outgoing mail queue ([ADR-0007](decisions/ADR-0007-outgoing-mail.md)) has its storage in schema v3 ([T19](logs/index.md)) and its daemon task, tested against loopback SMTP ([T21](logs/index.md)). The SMTP transport over TLS is implemented and tested the same way ([T23](logs/index.md)). JMAP submission waits for backlog C. Mail accounts and their passwords are stored in the encrypted profile, schema v4, and the daemon connects with them ([ADR-0008](decisions/ADR-0008-account-passwords.md), [T24](logs/index.md)). v3 profiles are refused.

The [adapter contract](design/provider-interface.md) is approved ([ADR-0009](decisions/ADR-0009-adapter-contract.md)). Its storage is in the schema since v6 ([T26, T27](logs/index.md)). The daemon's sync task implements the contract, including changes, checks of unknown outcomes, server pauses and refused changes ([ADR-0010](decisions/ADR-0010-refused-changes.md)). Its only adapter is synthetic, and no command queues changes.

## JMAP over loopback • 2026-12-22

The daemon tests now also use a [JMAP adapter](design/provider-interface.md#jmap-over-loopback) with scripted HTTP peers ([D28](research/protocol-trials.md#d28--jmap-in-the-daemon-tests), [T28](logs/index.md)). The installed binary still syncs synthetic accounts only. JMAP submission is next in the [backlog](backlog.md).

## JMAP submission over loopback • 2026-12-22

[F step 4](design/submission.md#step-4--loopback-jmap-submission) is implemented in daemon tests ([D29](research/protocol-trials.md#d29--jmap-submission), [T29](logs/index.md)). A shared login waits for its saved pause before claiming a send. No new packages or schema changes. The installed daemon still uses SMTP for stored accounts and has no Send command.

## IMAP over loopback • 2026-12-22

The daemon tests also use an [IMAP adapter](design/provider-interface.md#imap-over-loopback), with and without QRESYNC ([D30](research/protocol-trials.md#d30--imap-in-the-daemon-tests), [T30](logs/index.md)). A change that cannot be sent no longer stops its folder, or the folders after it, from syncing. The installed daemon is unchanged apart from that fix. Backlog C has no adapter left to build. Production TLS and login are [approved](design/connections.md) and not built yet.

## Schema v7 • 2026-12-22

[ADR-0011](decisions/ADR-0011-connections.md) approves how to connect to real servers. Its first step is done ([T31](logs/index.md)): accounts can hold IMAP, SMTP and JMAP servers, v6 profiles are migrated, and every server pause ends. `aetherd account add` still takes only an SMTP server.

The second step is done too ([T32](logs/index.md)): one TLS configuration for IMAP and JMAP, and a status that says when a certificate is not trusted, also for SMTP.

The third step is done ([T33](logs/index.md)): the IMAP adapter connects with TLS and logs in with a password. It passes its tests and worked against a local Dovecot ([D32](research/protocol-trials.md#d32--the-imap-adapter-against-dovecot)). It is still built for tests only.

The fourth step is done ([T34](logs/index.md)): the JMAP adapter finds its session over TLS and logs in with a password or a token. A run against a local Stalwart ([D33](research/protocol-trials.md#d33--the-jmap-adapter-against-stalwart)) found and fixed a bug that kept it from sending there. It was also built for tests only.

The fifth and last step is done ([T35](logs/index.md)): the daemon makes its adapters from the stored accounts, and `aetherd account add` takes IMAP and JMAP servers. It contacts them only as `aetherd serve --sync`, for test accounts. The real program synced with a local Dovecot and a local Stalwart in one session ([D34](research/protocol-trials.md#d34--the-daemon-against-dovecot-and-stalwart)). No hosted server was ever used.

## Drafts over JMAP • 2026-12-22

A JMAP send that is tried again now stores another draft if none on the server is exactly its message ([ADR-0007](decisions/ADR-0007-outgoing-mail.md#drafts-over-jmap--2026-12-22), [T36](logs/index.md)). Before, it could be deferred until its 8 attempts were used up. Leftover drafts stay on the server.

## Comparison instead of scans • 2026-12-22

[ADR-0012](decisions/ADR-0012-comparison.md) approves [finding changes without QRESYNC](design/uid-comparison.md). Its first step is done ([T37](logs/index.md)): a changed flag or a deletion no longer causes a full scan of the folder, and an idle poll lists nothing. CONDSTORE, which iCloud and Gmail have, is not used yet.

## CONDSTORE and Dovecot • 2026-12-22

[ADR-0012](decisions/ADR-0012-comparison.md) is complete ([T38](logs/index.md)). Without confirmed QRESYNC the adapter now uses CONDSTORE where available, checks for deletions by count and compares once a day. Without either extension, the comparison interval stays at ten minutes. [Dovecot with QRESYNC off](research/protocol-trials.md#d36--dovecot-without-qresync) passed in both modes. No hosted account was used. Next is keeping a malformed message from stopping its folder.

## Rejected IMAP answers • 2026-12-23

[ADR-0013](decisions/ADR-0013-rejected-answers.md) is complete ([T39](logs/index.md)). The IMAP adapter asks for the subject header instead of ENVELOPE. A message that the parser rejects no longer stops its folder and is stored with a placeholder if its subject cannot be read. [Local Dovecot](research/protocol-trials.md#d38--the-subject-header-against-dovecot) passed with neither extension, with CONDSTORE and with QRESYNC. No hosted account was used. Next is what is left before a real account.

## The copy a migration keeps • 2026-12-23

[ADR-0014](decisions/ADR-0014-migration-copy.md) is complete ([T40](logs/index.md)). `profile.v6.db` is deleted at the first unlock after 7 days, or as soon as an account is removed or its password is changed. After going back to it, no mail is sent until the user decides. Next are the recovery code and session locking.

## A real profile with a recovery code • 2026-12-23

[ADR-0015](decisions/ADR-0015-profile-recovery.md) is complete ([T41](logs/index.md)). `aetherd init` shows a recovery code, `aetherd confirm` makes the profile usable once the code was typed back, and `aetherd recover` sets a new passphrase with it. The profile is stored in `aether/profile`, and the invented accounts run only with `serve --synthetic`. Real accounts still wait for locking with the desktop session.

## Locking with the desktop session • 2026-12-23

[ADR-0016](decisions/ADR-0016-session-lock.md) is complete ([T42](logs/index.md)). Aether locks when a screen is locked and before the computer sleeps, and it does not unlock while it cannot hear logind. Nothing is left to build before a first test account at a hosted provider, which needs the user's approval.

## Reading mail • 2026-12-23

The window will use GTK4 ([ADR-0017](decisions/ADR-0017-user-interface.md)). What it needs from the daemon is built ([ADR-0018](decisions/ADR-0018-reading-mail.md), [T43](logs/index.md)): the profile keeps sender, subject, time and mailboxes (schema v8), JMAP fills them in, and `mail.sock` answers questions from a second, read-only connection. While Aether is unlocked, any program of the user can read mail there. IMAP messages have a sender and a time too since [T50](logs/index.md).

The text of real mail is fetched in the background after the list, and read with `mail-parser` ([ADR-0022](decisions/ADR-0022-message-text.md), [T51 and T52](logs/index.md)). The window says if it is cut off or still missing, fetches an opened message first, and lists the attachments ([T53](logs/index.md)). Saving them and HTML mail came later, see below. Damaged mail and broken connections were tried with local servers ([T54](logs/index.md)).

## The first window • 2026-12-23

`aether` shows the combined inbox and one message as plain text ([T44](logs/index.md), [what is built](design/user-interface.md#what-is-built)). It unlocks and locks Aether, is used with the keyboard, can be read by a screen reader, and has no network. It only shows mail. Nothing can be changed or written with it, and it was used with invented accounts only.

## Reading and starring • 2026-12-23

The window can mark mail as read or unread and star it ([ADR-0019](decisions/ADR-0019-changing-flags.md), [T45](logs/index.md), [design](design/changing-mail.md)). A change is stored before it is shown, sent after about a second, and never holds up later ones for good. Changes that the server did not accept are counted in the window. It worked against a local Dovecot and a local Stalwart ([D40](research/protocol-trials.md#d40--changed-flags-at-dovecot-and-stalwart-through-mailsock)).

## Archiving and deleting • 2026-12-23

The window can archive a message, move it to the trash and take that back within 10 seconds ([ADR-0020](decisions/ADR-0020-moving-mail.md), [T46](logs/index.md), [design](design/moving-mail.md#built)). A move is never sent twice by itself, because that can leave two copies. If Aether cannot find out whether it worked, the message comes back and the window says so. It worked against a local Dovecot and a local Stalwart, also with connections that broke right after the move was sent ([D42](research/protocol-trials.md#d42--moves-at-dovecot-and-stalwart-through-mailsock)). IMAP servers without the `MOVE` command refuse it, which probably includes iCloud.

## Mailboxes and deleting for good • 2026-12-23

The window can show every mailbox of every account, move a message from the trash or the archive back to the inbox, and delete a message in the trash for good ([ADR-0021](decisions/ADR-0021-deleting-for-good.md), [T47 to T49](logs/index.md), [design](design/deleting-for-good.md#built)). Right before it deletes, Aether checks again that the message is still in the trash and in no other mailbox. A deletion can be taken back for 10 seconds and not after that. It worked against a local Dovecot and a local Stalwart ([D43](research/protocol-trials.md#d43--back-from-the-trash-at-dovecot-and-stalwart), [D44](research/protocol-trials.md#d44--deleting-for-good-at-dovecot-and-stalwart)). No hosted account was used.

## HTML mail • 2026-12-24

The window shows HTML mail with WebKitGTK ([T55](logs/index.md), [design](design/user-interface.md#html-mail), [measurements](research/gui-frameworks.md#g4--html-mail-in-the-real-window--2026-12-24)). A mail cannot run, load or open anything, and no name is looked up for it. `v` changes between HTML and text. WebKitGTK is 2.54.5, without the known faults of 2.54.3 ([T56](logs/index.md)). The trials with it also found that WebKit could live up to 5 seconds longer than the lock, which is corrected.

## Saving attachments • 2026-12-24

The window lists the attachments of an open message with `a` and saves them into the download folder ([ADR-0023](decisions/ADR-0023-saving-attachments.md), [T57](logs/index.md), [design](design/saving-attachments.md#built)). A download takes turns with changes, goes on after a broken connection, and leaves nothing behind when it is stopped or Aether is locked. A saved file is not encrypted. It worked against a local Dovecot and a local Stalwart ([D48](research/protocol-trials.md#d48--saving-attachments-at-dovecot-and-stalwart)). Fastmail's own way was only imitated.

## The mouse • 2026-12-24

Everything in the window works with the mouse too: a row of buttons, one click to open, a click to star ([T58](logs/index.md), [design](design/user-interface.md#the-mouse)).

**Several accounts** work in the daemon and in the window, where "All inboxes" shows them together. This was tried with invented accounts and local servers only.

## Accounts in the window • 2026-12-24

The window shows the accounts with their state in words, and adds and removes them ([ADR-0025](decisions/ADR-0025-accounts-in-the-window.md), [T59](logs/index.md), [design](design/accounts-in-the-window.md)). Every change needs the passphrase. The daemon locks, changes and unlocks in one go, and a screen lock meanwhile always comes last. A login is checked only with `serve --sync`, and the one for sending only when mail is sent. It worked against a local Dovecot and a local Stalwart. The terminal can still do the same, and changing a password works only there.

## Writing mail • 2026-12-24

The window writes, answers, forwards and sends mail, with files ([ADR-0026](decisions/ADR-0026-writing-mail.md), [T60](logs/index.md), [design](design/writing-mail.md#built)). Drafts are saved while typing and stay on this computer. A sent mail can be taken back for 10 seconds, and only `serve --sync` sends. The outbox shows what has not reached everybody, and asks the user where it is unclear. Connections were cut, the daemon killed and Aether locked at every point, and no mail arrived twice ([D51](research/protocol-trials.md#d51--sending-while-things-break)). Only local servers were used. The profile is now v10.

Nothing is left to build before a first test account at a hosted provider. The first one, at Gmail, synced completely ([ADR-0024](decisions/ADR-0024-first-hosted-account.md), [D49](research/protocol-trials.md#d49--the-first-sync-with-gmail)). Since 2026-12-26 it is used for changes too, but only with mails that the trial sent itself. Sending, stars, moves, deleting for good and `IDLE` worked there. The files of a long mail did not, which is corrected ([D53](research/protocol-trials.md#d53--changes-and-sending-at-gmail), [T63](logs/index.md)).

## New mail without the wait • 2026-12-25

New mail shows after one to two seconds instead of up to 30 ([ADR-0027](decisions/ADR-0027-new-mail.md), [T61](logs/index.md), [design](design/new-mail.md#built)). The server says that something changed, over IMAP for the inbox and over JMAP for the whole account, and Aether then looks right away. The look every 30 seconds stays as the safety net. It worked against a local Dovecot and a local Stalwart ([D52](research/protocol-trials.md#d52--new-mail-over-idle-and-the-event-source)). No package, profile version or window code changed.

## A nicer window • 2026-12-26

The mailboxes stay at the side, the colours are neutral and dark, buttons have icons, and `?` shows all keys ([ADR-0028](decisions/ADR-0028-look-and-order.md), [T64](logs/index.md), [design](design/user-interface.md#the-look)). The list can be sorted by time, unread first, by sender and by subject. The package has an icon and an entry for the launcher. No package and no profile version changed. Accounts fold at the side, one is open at most, and the form for a new account fills in the servers of Gmail ([T65](logs/index.md)).

## Mail UI preview • 2026-12-26

The [offline prototype](design/mail-preview.html) demonstrates one-click account switching, the combined list, reader and composer. The [checks](logs/index.md) use fictional accounts. The preview was reviewed against T65.

## Faster account switching • 2026-12-26

The [GTK window](design/user-interface.md#the-look) now opens each inbox directly. The combined list and reader identify the account. The [optional local metadata](design/ipc.md#mailsock) adds unread totals and attachment marks without a profile or sync change. [T66](logs/index.md) passed the Nix checks and isolated native trials, including a T65 daemon. The local launcher was switched to T66. The existing daemon was left running.

## First window on dwl • 2026-12-26

[T67](logs/index.md) fixes the clipped unlock page by applying the start layout before presenting the window. The local launcher was switched to T67. The daemon and profile were unchanged.

## Attached images in the reader • 2026-12-27

[ADR-0029](decisions/ADR-0029-attached-images.md) is implemented in the window and daemon. **Show attached images** or `Shift+V` previews bounded PNG and JPEG parts of the open HTML message, and the ordinary reader continues to block remote content. [T70](logs/index.md#t70--show-attached-images) records the synthetic trials. The live Gmail launcher was still on T67 at this point.

## Composer file picker and reader theme • 2026-12-27

**Attach** and `Ctrl+O` browse local files and add them through the draft attachment queue. Send waits for both typed-path validation and the upload into the draft. The default HTML surface follows the dark window and authored colors can still take effect. [T71 verification and image investigation](logs/index.md#t71--composer-file-picker-and-html-canvas)

The local Gmail launcher was switched to T71. The packaged window passed the picker trial with a T67 daemon. The live Gmail daemon was left in place during that rollout.

## Full-scan queue delay • 2026-12-27

The daemon rechecks a folder's queued changes in the visit that publishes its full scan and finishes catching up. A second expired write resets the position and takes the normal account backoff. [T72 verification](logs/index.md#t72--resume-queued-changes-after-a-full-scan)

On 2026-12-28 the local Gmail launcher and daemon moved to T72. The daemon restarted locked and registered with logind. T71 remains available for rollback.

## Reconnect check at Gmail • 2026-12-29

A star that was set without a network reached Gmail, and nothing was lost or doubled. It took minutes instead of seconds, and the account showed as up to date while Wi-Fi was off. A call to the server that is running when the network goes away can hold up the account for 5 minutes ([D54](research/protocol-trials.md#d54--a-star-without-a-network-at-gmail), [T73](logs/index.md#t73--reconnect-check-at-gmail)). Since [T74](logs/index.md#t74--a-limit-on-silence-in-a-call) the code gives up after 60 seconds of silence. The local launcher and daemon have it since [T75](logs/index.md#t75--rollout-of-t74-and-the-check-at-gmail). The same trial then passed: the outage was noticed after 60 s, and the star was at Gmail 27 s after the reconnect ([D55](research/protocol-trials.md#d55--the-same-with-a-limit-on-silence)).

## Suspend check at Gmail • 2026-12-29

Aether locked before the suspend and was up to date 10 s after the unlock. A star set right before the suspend was not lost ([D56](research/protocol-trials.md#d56--a-star-right-before-a-suspend-at-gmail), [T76](logs/index.md#t76--suspend-check-at-gmail)).

## Folders that take turns • 2026-12-29

[ADR-0030](decisions/ADR-0030-folder-turns.md) is built and passed at a local Dovecot ([T77](logs/index.md#t77--folders-that-take-turns), [D57](research/protocol-trials.md#d57--20000-mails-at-dovecot-with-a-user-who-does-not-wait)). A long scan or an ordinary look no longer holds up changes, opened messages, files and mail to send, and the inbox is looked at every 30 seconds during a scan. The user's Aether has it since [T78](logs/index.md#t78--rollout-of-t77-and-the-star-at-gmail). At Gmail a star in the middle of a look leaves within a second, and an opened file and a move are not held up either ([T79](logs/index.md#t79--two-proposals-and-the-last-checks-at-gmail)).

## An external editor • 2026-12-29

[ADR-0031](decisions/ADR-0031-external-editor.md) is built ([T80](logs/index.md#t80--an-external-editor), [design](design/external-editor.md#built)). `Ctrl+E` opens the text of a draft in Neovim, Vim, Helix, nano or another terminal editor, in a terminal of its own. The file stays in memory that is never swapped out, and a lock ends the editor. The window also fits on half a screen now. The user's launcher has it since [T82](logs/index.md#t82--rollout-of-the-editor-and-dark-mail).

## Dark mail • 2026-12-29

[ADR-0032](decisions/ADR-0032-dark-mail.md) is built ([T81](logs/index.md#t81--dark-mail), [design](design/dark-mail.md#built)). Mail with a white background and no colour for its text could not be read since T71. Now WebKit's own filter darkens designed mail, mail that is dark already stays as it is, and `b` shows the original colours. The user's launcher has it since [T82](logs/index.md#t82--rollout-of-the-editor-and-dark-mail).

## Pictures from the internet • 2026-12-29

[ADR-0033](decisions/ADR-0033-remote-pictures.md) is built ([T83](logs/index.md#t83--pictures-from-the-internet), [design](design/remote-pictures.md#built)). The daemon loads the pictures of a mail that is opened, so its sender learns that. The text does not wait for them. Invisible pictures and those in the spam folder are not loaded, and no address at home can be reached. A white logo on a dark bar can be seen in darkened mail. The user's Aether has it since [T84](logs/index.md#t84--rollout-of-the-pictures).

## The calendar, for reading • 2026-12-30

Steps 1 and 2 of the [calendar](design/calendar.md#built) are built ([ADR-0034](decisions/ADR-0034-calendar.md), [T85](logs/index.md#t85--events-and-their-dates), [T86](logs/index.md#t86--calendars-from-a-link)). Aether reads a calendar from its secret link every 30 minutes, keeps the events as the server sent them, and lists the next 30 days on the page **Calendar**. Nothing can be changed there. The dates of repeating events are calculated by own code, which was compared with `python-dateutil` in 35,000 cases. The profile is now v11. All of it was built in the cloud, with invented calendars. It is on the branch `calendar`, was never built as a package and never saw a real link.

## GTK window • 2026-12-30

The calendar reached the laptop in [T88](logs/index.md#t88--rollout-of-the-calendar). The [window redesign](design/user-interface.md#the-look) in [T89](logs/index.md#t89--a-clearer-window) followed in [T92](logs/index.md#t92--rollout-of-t89-to-t91). It keeps the dark two-pane layout and existing commands. The inbox now shows local sender initials, the reader wraps long subjects, and the toolbar and message rows adapt to the space beside the sidebar.

## Audit • 2026-12-30

An audit of the whole source found six problems, and the first three are fixed ([T90](logs/index.md#t90--an-audit-and-its-first-fixes)): an undo that was confirmed too late, renamed folders that stopped deleting and archiving, and late answers in the window. [T91](logs/index.md#t91--the-rest-of-the-audit) fixes the rest: mail that waited for hours after the clock was corrected, a test that failed on a busy computer, and an unread count that took most of the time of a new list. The user's Aether has all of it since [T92](logs/index.md#t92--rollout-of-t89-to-t91).
