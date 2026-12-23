# Marking mail as read and starring it • approved • 2026-12-23

Approved in [ADR-0019](../decisions/ADR-0019-changing-flags.md) with the recommended answers. Built in [T45](../logs/index.md), see [what differs](#built).

Until now the window could only show mail. This is the first way to change something from it. It adds two questions to [mail.sock](ipc.md#mailsock) and changes what happens to changes that get stuck. No new table and no new package.

## What exists

The profile has a queue of changes per folder ([sync.rs](../../crates/storage/src/sync.rs)). The IMAP and JMAP adapters can set and clear one flag, and know when the outcome is uncertain. Nothing puts a change into the queue yet.

## Proposal

### 1. Asking for a change

The window names the account, the folder and the server's ID of the message, not the number from the list, because a number can be used again. The daemon stores the change and then answers. From then on it survives a lock, a crash and a time without a network.

- **Only `$seen` and `$flagged`** can be changed this way. Everything else is refused.
- **What was not sent yet is replaced.** Starring and unstarring at once sends nothing.
- **The account's task is woken,** waits one second for more changes and sends them. Today it looks every 30 seconds. A pause that the server asked for still holds.

### 2. Showing it at once

The reading connection puts the waiting changes on top of what the server last said. The stored flags stay the server's, because the comparison for IMAP needs them. Once the server confirms, the stored flags and the queue change in one transaction, so the star does not flicker.

### 3. Changes that get stuck

Today a change waits for the user in two cases, and holds up every later change in the same folder:

- the folder had to be scanned again while the change was waiting
- the connection broke while it was sent, and three checks did not find it on the server

That was meant for changes in general. For marking as read it would be a trap: it happens with every message that is opened, and the first stuck one would silently stop all others.

- **After a new scan, waiting changes are sent.** The server's ID contains the folder's epoch, so it cannot name another message. If the message is gone, the server says so.
- **A change that was not confirmed is given up after the three checks.** It is still never sent twice. It joins the refused ones, and the list shows again what the server says.
- **The window says how many changes did not arrive,** until the user dismisses that.

A change that is given up could still take effect late. For a flag that is harmless, and the next sync shows it. Moving and deleting mail will need their own rule.

### 4. In the window

`s` stars, `u` marks as read or unread, in the list and in an open message. Starred mail gets a star in the list, and a screen reader says so.

## Decisions for the user

1. **Who may change flags?** Recommended: any program of the user while Aether is unlocked, as for reading, and only these two flags. Deleting and sending mail get their own decision.
2. **When is a message read?** Recommended: as soon as it is opened. The server learns that, and so do other mail programs. Senders do not.
3. **Stuck changes as in section 3?** Recommended.

## Order of work

1. Storage: the change, the view with waiting changes, confirming, giving up.
2. Daemon: the two questions, waking the task, invented accounts that accept changes.
3. The window.
4. A check against Dovecot and Stalwart on this computer.

## Built

The storage part is [flag.rs](../../crates/storage/src/flag.rs), the questions are in [reading.rs](../../crates/daemon/src/reading.rs) and the sending is in [mailbox.rs](../../crates/daemon/src/mailbox.rs). Where it goes beyond the proposal:

- **A check only counts if the server can be reached.** Three checks used to be over within seconds when the network was gone, and the change would then have been given up for that. Now a check without an answer ends the round, and the next one comes after the server has answered something else.
- **The window changes only the message that it showed.** It keeps the server's name of each row, so a key never hits another message that got the number meanwhile.
- **A round for a change visits only the folders where one waits.** The others keep their 30 seconds.
- **No comparison after an own change.** IMAP servers without CONDSTORE used to get a request for all flags of the folder after each change, only to show Aether its own change. The confirmed flag is now stored at once.
- **A change for a message that a new scan did not find** counts as refused without asking the server.
- **The status has no `review-N` any more,** because nothing waits for the user now.

Known limits:

- A change that is given up counts as one number. The window does not say which message it was.
- The window asks for the row again before each change, so a slow profile delays the key.
- After a lost connection, a change waits for the next attempt, at most a minute.
- The whole queue is read for each question about rows. That matters only if someone changes thousands of messages without a network.
