# Decisions

[ADR-0001](ADR-0001-sync-core.md) covers the approved direction and initial implementation. Link user authorization and scope before marking accepted. Preserve superseded decisions and link successors. Unaccepted details remain proposals.

[ADR-0002](ADR-0002-encryption.md) requires application-managed encryption at rest.

[ADR-0003](ADR-0003-storage.md) records the encrypted storage implementation scope and trade-offs.

[ADR-0004](ADR-0004-synthetic-daemon.md) defines the synthetic background service trial.

[ADR-0005](ADR-0005-lock-and-cancellation.md) adds Tokio, cancellable providers and a separate lock path.

[ADR-0006](ADR-0006-lock-follow-ups.md) disables core dumps, sets the submission-on-lock rule, defers D-Bus triggers, sets W9 conditions and pre-authorizes verified commits.

[ADR-0007](ADR-0007-outgoing-mail.md) approves the outgoing mail queue: a per-recipient ledger, no automatic resend of unknown outcomes, schema v3, 8 attempts and a 50 MiB cap.

[ADR-0008](ADR-0008-account-passwords.md) keeps account passwords in the encrypted profile instead of the desktop keyring, and adds schema v4.

[ADR-0009](ADR-0009-adapter-contract.md) approves the adapter contract, schema v5 and one login per account.

[ADR-0010](ADR-0010-refused-changes.md) gives changes the server refused their own state, in schema v6.

[ADR-0011](ADR-0011-connections.md) approves TLS, login and pause rules for real servers and their libraries, and adds schema v7 with the first migration.

[ADR-0012](ADR-0012-comparison.md) adds a comparison with the stored messages to the adapter contract, for servers without confirmed QRESYNC, and sets its intervals.

[ADR-0013](ADR-0013-rejected-answers.md) asks IMAP servers for the subject header instead of ENVELOPE, and stores a placeholder for a message that cannot be read.

[ADR-0014](ADR-0014-migration-copy.md) deletes the copy that a migration keeps after 7 days, or with a removed account or changed password, and marks waiting mail in it as unknown.

[ADR-0015](ADR-0015-profile-recovery.md) gives the real profile its own folder and a recovery code that has to be typed back before the profile counts.

[ADR-0016](ADR-0016-session-lock.md) locks Aether with every screen lock and before sleep, refuses to unlock without logind, and adds `dbus` with the system's `libdbus`.

[ADR-0017](ADR-0017-user-interface.md) picks GTK4 without libadwaita for the window, and WebKitGTK for HTML mail with everything remote blocked and no network.

[ADR-0018](ADR-0018-reading-mail.md) stores sender, date and mailboxes, and adds a socket through which any program of the user can read mail while Aether is unlocked.

[ADR-0019](ADR-0019-changing-flags.md) lets any program of the user mark mail as read and star it, and lets no such change hold up later ones for good.

[ADR-0020](ADR-0020-moving-mail.md) lets the same programs archive mail or move it into the trash, never sends a move twice by itself, and creates a missing archive folder.

[ADR-0021](ADR-0021-deleting-for-good.md) lets the same programs delete mail for good, only from the trash, and move it back from there to the inbox.

[ADR-0022](ADR-0022-message-text.md) has `mail-parser` read the text of messages, keeps the text of all mail and the HTML of the last 90 days, and changes the profile to v9.

[ADR-0023](ADR-0023-saving-attachments.md) has the window save attachments into the download folder, fetched by the daemon in pieces, and lets the login of a Fastmail account go to Fastmail's download domain.

[ADR-0024](ADR-0024-first-hosted-account.md) allows the first account at a hosted provider: Gmail over IMAP with an app password. It is an existing account, and a trial changes only mails that it sent itself.

[ADR-0025](ADR-0025-accounts-in-the-window.md) lets the window add and remove accounts through the control socket, with the passphrase each time, and changes the socket rule of ADR-0008.

[ADR-0026](ADR-0026-writing-mail.md) lets the user write mail: drafts only on this computer, any program of the user may send, 10 seconds to take a mail back, `lettre` as the builder, and the profile v10.

[ADR-0027](ADR-0027-new-mail.md) lets servers tell Aether about new mail, with IMAP `IDLE` at the inbox and the JMAP event source, and keeps the look every 30 seconds.

[ADR-0028](ADR-0028-look-and-order.md) gives the window its look: the mailboxes at the side, icons, neutral dark colours, a list that can be sorted, and an entry for the launcher.

[ADR-0029](ADR-0029-attached-images.md) approves bounded attached image previews after an explicit reader action.

[ADR-0030](ADR-0030-folder-turns.md) puts what the user waits for before the rest of a round, looks at the inbox first and `All Mail` last, and lets a scan be left between two pages.

[ADR-0031](ADR-0031-external-editor.md) opens the text of a draft in the user's editor, in a terminal of its own, with the file in memory that is never swapped out.

[ADR-0032](ADR-0032-dark-mail.md) darkens designed mail with a filter of WebKit, leaves mail alone that is dark already, and shows the original colours with `b`.

[ADR-0033](ADR-0033-remote-pictures.md) loads the pictures of an open mail through the daemon, except invisible ones and those in spam, keeps dark bars dark, and shows attached pictures without a key.

[ADR-0034](ADR-0034-calendar.md) approves the first two steps of the calendar: own code for events and dates after a trial, `jiff` for time zones, and a calendar from a secret link that can only be read, in the profile v11.
