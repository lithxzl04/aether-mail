# Archiving and deleting mail • approved • 2026-12-23

Approved in [ADR-0020](../decisions/ADR-0020-moving-mail.md) and built in [T46](../logs/index.md), see [what differs](#built). The user chose that Aether creates a missing archive folder, and that deleting for good gets a proposal of its own. The text below follows that. The tests behind it are in [D41](../research/protocol-trials.md#d41--moving-mail).

[ADR-0019](../decisions/ADR-0019-changing-flags.md) lets the window change two flags and leaves moving and deleting to a decision of their own. This is that decision. It needs no new package, no new table and no new profile version.

## What the servers do

- **JMAP** keeps the message's ID and changes the list of mailboxes it is in. The same request twice gives the same result.
- **IMAP** has `UID MOVE` ([RFC 6851](https://www.rfc-editor.org/rfc/rfc6851.html)). The message gets a new ID in the other folder. The server must keep it in at least one of the two folders, so a failed move cannot lose it.
- **An IMAP server without `MOVE`** needs three commands: copy, mark as deleted, remove. iCloud seems to be one. The only list of its extensions after login that we found is from 2019.

A second `UID MOVE` is harmless only once the first has ended. Local Dovecot copied the message twice in 60 of 60 cases when the connection broke and the command was sent again at once. That decides section 3.

## Proposal

### 1. What the two actions mean

- **Archive** takes the message out of the inbox and puts it into the archive. Other JMAP mailboxes it is in stay.
- **Delete** moves it into the trash and out of every other mailbox, as [RFC 8621 §4.6](https://www.rfc-editor.org/rfc/rfc8621.html#section-4.6) describes. Aether removes nothing for good. The provider empties the trash: iCloud and Gmail after 30 days, Yahoo after 7 (D41).

There is no general move to any folder yet. The window has no way to choose one.

### 2. Finding the archive and the trash

The server marks these folders with a role. JMAP roles are read already. For IMAP the role comes with the folder list ([RFC 6154](https://www.rfc-editor.org/rfc/rfc6154.html)), and Aether starts to keep it.

- **The role wins over the name.** iCloud can have a folder `Trash` without the role next to `Deleted Messages` with it.
- **Without a role, an exact name counts:** `Archive` or `Archives`, and `Trash`, in any case. Outlook showed `Archive` without a role in 2018.
- **Two folders that fit equally well count as none.** Aether does not guess.
- **If there is no archive,** Aether creates `Archive` when it sends the first move into it. Stalwart has none by default. Creating it twice is harmless, because the server refuses a second folder with that name.
- **If there is no trash,** the action is refused and the window says so. Only the archive was decided.
- **Gmail's `All Mail` is not used as an archive.** It is a view of all messages, and what a move into it does is untested. Gmail would get a label `Archive`.

### 3. A move that gets stuck

- **It is never sent twice by itself.** After a broken connection Aether only looks whether the message is still in the inbox, up to three times.
- **If it is gone from there,** the move is done.
- **If it is still there after three looks,** Aether gives up. The message shows up in the inbox again, and the window counts it with the changes that did not arrive. The user can ask again.
- **After a new scan of the folder,** a move that was not sent yet goes on, like a flag.

This is the rule for flags, for a different reason. Waiting a second before sending again avoided the duplicates on Dovecot, but no delay is right for every server.

What remains: a server could carry out the old command after Aether gave up. Then the message leaves the inbox late. If the user asked again in the meantime, there can be two copies. No case is known in which mail is lost.

### 4. Servers without `MOVE`

The first version refuses the action there and says why. It never uses a plain `EXPUNGE`, which also removes messages that another program had marked.

A second step could add copy, mark, `UID EXPUNGE` for servers with UIDPLUS. The profile would have to remember that the copy was confirmed before anything is removed. A lost answer to the copy leaves the original in the inbox and maybe a copy in the trash. This is worth building once a test account shows that iCloud still has no `MOVE`.

### 5. Undo

The message disappears from the list at once, but the move is sent only 10 seconds after it was asked for. Until then `z` takes the last one back, without the server ever knowing. Without a network this works for longer.

- After a lock or a crash the move is still stored and is sent at the next chance.
- Later flag changes in the same folder wait behind it. They still show at once.
- After it was sent, a message can be moved back to the inbox from the trash or the archive ([ADR-0021](../decisions/ADR-0021-deleting-for-good.md)).

### 6. In the window

`e` archives, `d` deletes, `z` takes back, in the list and in an open message. The selection goes to the next message. From an open message the window goes back to the list, because opening the next one would mark it as read.

The window says what happened and that `z` undoes it, also to a screen reader.

### 7. On `mail.sock`

One new question to archive or delete, and one to take the last one back. Both name the message like a flag change does, so they cannot hit another one. A program can ask only for these two moves.

## Decisions

1. **Delete means the trash.** The user also wants to delete for good, as a separate action. That cannot be undone and is not part of this step. It needs its own proposal and a way to see the trash.
2. **Any program of the user may archive and delete** while Aether is unlocked. The risk is larger than for flags: such a program could move all mail into the trash, and the provider then removes it after 7 to 30 days. Aether cannot tell its own window from another program of the same user.
3. **A missing archive folder is created.** One key press can therefore add a folder that all mail programs show.
4. **Servers without `MOVE` are refused** until a test account needs section 4.

## Order of work

1. Storage: moves in the queue, hiding the message, taking back, confirming, giving up.
2. The adapters: IMAP roles and `UID MOVE`, the JMAP change, the delay.
3. `mail.sock` and the window.
4. A check against Dovecot and Stalwart on this computer, with connections that break.

**Way back:** remove the two questions. The profile keeps its version. An older Aether refuses a move that it finds in the queue, because it does not know the form.

## Built

The queue and what lists leave out are in [moving.rs](../../crates/storage/src/moving.rs), the waiting and the rules for a stuck move in [mailbox.rs](../../crates/daemon/src/mailbox.rs), and the servers' side in the [IMAP](../../crates/daemon/src/mailbox/imap.rs) and [JMAP](../../crates/daemon/src/mailbox/jmap.rs) adapters. The way back from the trash and deleting for good came later ([design](deleting-for-good.md#built)). Details that the proposal left open:

- **`OK` alone does not settle an IMAP move.** The server also says that if the message was gone already. Without `COPYUID` for this message Aether looks at the inbox first. The same after most refusals, because a server may answer `NO` and still have moved the message.
- **A new archive is subscribed** on IMAP, because many programs show only subscribed folders. If all folders of the account are inside the inbox, the new one is too.
- **Before it makes an archive on JMAP,** Aether reads the mailboxes again. Their names can be ten minutes old, and somebody may have made one.
- **A flag cannot be changed while a move waits.** The change would be sent after the move, when an IMAP message has another ID.
- **If somebody else moved or deleted the message meanwhile,** that is no error. It is out of the inbox, which was the wish.
- **Taking back and sending cannot cross.** The storage thread looks at the queue again in the same step that claims the move. Before [T90](../logs/index.md#t90--an-audit-and-its-first-fixes) these were two steps. A `z` between them was confirmed, and the move was sent all the same.
- **The 10 seconds are stored as a time of day.** If the clock is set back meanwhile, the move is sent at once.

Known limits:

- Each move is one command. A hundred archived messages are a hundred commands.
- `z` goes back through everything archived or deleted since the window was unlocked, but only the last 10 seconds of it can still be undone.
- In Gmail, archiving over IMAP would make a label `Archive`.
