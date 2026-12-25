# How the window reads mail • approved • 2026-12-23

Approved in [ADR-0018](../decisions/ADR-0018-reading-mail.md), with a different answer for section 3 than first proposed. All steps of the [order of work](#order-of-work) are built ([T43 and T44](../logs/index.md)). It changes the profile (schema v8) and the [adapter contract](provider-interface.md), and adds a second way into the daemon.

## Problem

The window cannot show a list of mail yet, for three reasons:

- **Nothing to show.** The profile keeps one text per message, and no sender, subject or date.
- **No inbox.** An IMAP folder is stored on its own, but a JMAP account is stored as one, with its mailboxes as a list of IDs. Nothing says which of them is the inbox.
- **No way to ask.** The [control socket](ipc.md) answers one short request and closes. While it unlocks, everyone else waits.

## Proposal

### 1. Store what a list needs

- Each message gets its **sender, subject and the time the server received it.** The date in the mail itself is chosen by the sender, who could stay on top of the inbox forever.
- A table of **mailboxes** with name and role, such as inbox or trash. An IMAP folder and a JMAP mailbox are both one row.
- A table of **which message is in which mailbox,** sorted by time. It also holds what decides whether a row is visible, so a list never has to open the messages it skips.

A v7 profile is changed in one transaction. Accounts, waiting changes and outgoing mail stay. **Synced mail is deleted and fetched again,** because nobody kept its sender or date. A waiting change needs a look by the user afterwards, as after any rescan. An older `aetherd` refuses the new profile.

IMAP needs a parser for names such as `=?utf-8?q?J=C3=BCrgen?=`. That is chosen together with message bodies. Until then the list is built for the invented accounts and JMAP, whose servers send names ready to use.

### 2. A socket for reading, and a second connection to the profile

`mail.sock` sits beside the control socket, with the same owner and peer checks. A connection stays open and carries one question and one answer at a time, as JSON with its length in front. `serde_json` is already in use.

|Question|Answer|
|---|---|
|mailboxes|accounts, mailboxes, names, roles|
|order of some mailboxes|the numbers of all messages in them, newest first or [sorted](user-interface.md#the-look), at most 65,536 per answer|
|rows for up to 200 numbers|sender, subject, time, flags|
|one message|its text|
|wait for a change|answers once something changed, at most twice a second. Asked on a connection of its own|

- **The window first gets the whole order, then only the rows in view.** So the scroll bar is right, any jump is fast, and the selected message stays selected when new mail arrives.
- **Answers come from a second, read-only connection.** The storage thread is busy while it saves synced mail, for up to 0.83 s per page in an earlier trial ([T18](../logs/index.md)). Readers do not wait for that.
- **A number is only for showing.** A later change will name the account, the folder and the server's ID, because a number can be used again for another message.
- **Limits:** 4 connections, 100 mailboxes in one order, 200 rows, and 2 seconds to accept an answer. The exact questions are in [ipc.md](ipc.md#mailsock).

### 3. Who may read

Any program that runs as the user, while Aether is unlocked. The socket checks the user and nothing else. The window unlocks through the control socket, and opening it again needs no passphrase.

This is a change: until now no other program could get mail out of the daemon. The user chose it over asking for the passphrase on every connection, which would have kept other programs out at the price of typing it each time the window opens.

### Locking

A lock closes the reading connection to the profile before it reports `locked`, interrupts a question that is still running, and closes every window's connection. The window then drops all mail and shows only the lock screen. Like the daemon, it allows no core dumps.

## Measured

SQLCipher 4.21.0 on the development laptop, 111,000 invented messages in a 190 MB file, 98,790 of them in two inboxes. Run with the `sqlcipher` shell, not with Aether's code.

|Question|Time|
|---|---|
|Whole order of both inboxes|24 to 36 ms|
|50 rows with the start of their text|4 ms the first time, then 0.3 to 0.4 ms|
|Newest 50 while mail is saved, on a second connection|half within 0.09 ms, slowest of 162,000 4.6 ms|
|For comparison, saving a page of 125 messages|half within 9 ms, slowest 314 ms|
|Jump to row 50,000 with a plain index|0.8 to 1.3 s|

The table of mailboxes costs time when mail is saved: 9.7 to 10.0 instead of 8.6 to 8.8 ms for half of the pages. Scanning 50,000 known messages again takes about 5 s instead of 1.5 s, in the background.

## Other ways

- **The window opens the profile itself.** It would need the key, and every change to the profile would have to be made in two programs.
- **D-Bus.** Meant for short messages, and a bus would then carry mail.
- **Ask for "50 rows from position N".** Less to send, but positions move whenever mail arrives.
- **Ask for the passphrase on every connection.** See section 3. It can still be added.

## Order of work

1. Schema v8 with the migration, the wider adapter contract, and the invented accounts. Done.
2. JMAP: names, dates and mailbox roles. Done.
3. `mail.sock`, the reading connection and locking. Done.
4. The window. Done, see [what is built](user-interface.md#what-is-built).

## Known limits

- The whole order grows with the mailbox. A million messages would be around 10 MB and a third of a second for each update, by calculation.
- An IMAP message whose time the server writes wrongly sorts last. Others have sender and time since [T50](../logs/index.md).
- A JMAP mailbox inside another shows only its own name. New names appear within 10 minutes.
- Conversations are not part of this. They need more headers.
- Changes are described [separately](changing-mail.md).
- Search is not part of this either. The profile can already do it, for one folder at a time.
