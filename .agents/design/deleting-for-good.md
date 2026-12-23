# Deleting mail for good • approved • 2026-12-23

Approved in [ADR-0021](../decisions/ADR-0021-deleting-for-good.md). The user chose the trash as the only place, any program of the user, and the way back to the inbox. It is built in [T47 and T48](../logs/index.md), see [what differs](#built). It belongs to [archiving and deleting](moving-mail.md) ([ADR-0020](../decisions/ADR-0020-moving-mail.md)).

Everything Aether can do so far can be undone, at least for the days that the provider keeps its trash. This cannot. That is the only hard part of it. The commands are simple.

## What the servers do

- **JMAP** has one request that destroys a message in all its mailboxes ([RFC 8621 §4.6](https://www.rfc-editor.org/rfc/rfc8621.html#section-4.6)).
- **IMAP** needs two commands: mark the message as deleted, then `UID EXPUNGE` for exactly this message ([RFC 4315 §2.1](https://www.rfc-editor.org/rfc/rfc4315.html#section-2.1)). The plain `EXPUNGE` also removes what other programs have marked, so Aether never uses it.
- **Gmail over IMAP does something else in the inbox.** What happens to a message that is removed from its last visible folder is a setting of the account: [archive, move to the trash, or delete](https://developers.google.com/workspace/gmail/api/reference/rest/v1/ImapSettings). Reports say that [archive is the default](https://gmail.googleblog.com/2008/10/new-in-labs-advanced-imap-controls.html), and that removing it from the trash is what deletes it. Medium confidence, not tested.
- **Doing it twice is harmless,** unlike a move. IMAP does not give the number of a removed message to another one while the folder stays the same ([RFC 9051 §2.3.1.1](https://www.rfc-editor.org/rfc/rfc9051.html#section-2.3.1.1)), and JMAP answers that the message does not exist.

## Proposal

### 1. Only from the trash

A message can be deleted for good only when it is in the trash. In the inbox `d` keeps its meaning.

- One wrong key can never destroy a message. It takes two separate actions in two places.
- It means the same at every provider, also at Gmail.
- The cost: removing one sensitive message takes a visit to the trash.

The other way is a second key in the inbox, such as `Shift+D`. It is faster, but it sits next to `d`, and Gmail may only archive the message while Aether says that it is gone.

### 2. The window has to show the trash first

It shows only the inbox now. So the first step is choosing a mailbox, which is on the list for the window anyway. With it comes a way back: a key in the trash that moves a message to the inbox. That is a third move besides the two of ADR-0020.

### 3. Taking it back

As with a move: the message disappears at once, the server is told 10 seconds later, and `z` takes it back until then. There is no question to confirm. People answer those without reading, and the two steps of section 1 already protect against a wrong key.

### 4. When it gets stuck

The same rule and the same code as for a move: look up to three times, then give up and say so. If the connection breaks between the two IMAP commands, the message stays in the trash, marked as deleted. Another mail program may then remove it, which is what the user wanted.

IMAP servers without `UID EXPUNGE` refuse the action.

### 5. What stays behind

Aether removes the message, its text and its search entries from the profile. What it cannot reach: backups of the provider, copies in other mail programs, and the recipient's or sender's own copy. The window should not promise more than "deleted from the server".

### 6. Not part of this

Emptying the whole trash with one key. It is the same command for many messages at once, and the provider does it after some days.

## The questions and what was recommended

1. **Where from?** Only from the trash (recommended), or also from the inbox with a key of its own.
2. **Who may do it?** Any program of the user could ask for the other changes so far, because Aether cannot tell its own window from another program. Here the risk is larger. A harmful program can already move all mail to the trash, but then 7 to 30 days are left to notice it. With this they shrink to 10 seconds.
   - **Ask for the passphrase** before the first deletion for good (recommended). It counts only for the connection that sent it, until the window closes or Aether locks. Counting it for the whole unlock would let every other program through after the first time.
   - **Any program,** as before. Simplest, with the risk above.
   - **Not over `mail.sock` at all.** Then the window cannot do it either, only a command in the terminal that asks for the passphrase.

   The passphrase stops a program that simply asks `mail.sock`. It does not stop one that presses keys in the window after the passphrase was typed, which compositors such as dwl allow every program to do, or one that imitates the question. So it raises the effort and is not a wall.
3. **A way back from the trash** to the inbox, as in section 2 (recommended).

## Order of work

1. Choosing a mailbox in the window, and the way back from the trash.
2. Deleting for good: queue, both adapters, `mail.sock`, the key.
3. A check against Dovecot and Stalwart on this computer, with broken connections.

No new package and no new profile version are expected.

## Built

It is a move to nowhere, so waiting, taking back, looking and giving up are the code of [archiving and deleting](moving-mail.md#built). Details that the proposal left open:

- **A message that is also in another mailbox is not deleted for good.** With JMAP it can be in the trash and in a label at once. [RFC 8621 §4.6](https://www.rfc-editor.org/rfc/rfc8621.html#section-4.6) says not to destroy such messages. The window says why nothing happened.
- **Aether looks again right before it deletes.** With JMAP a message keeps its ID wherever it goes, so somebody may have taken it out of the trash meanwhile. The server is told to delete it only if nothing changed since that look (`ifInState`). If the account changes three times in between, it is tried again later.
- **With IMAP a rescued message is safe anyway,** because it has another ID in the other folder.
- **If the server marks the message but refuses to remove it,** Aether takes the mark off again. If it only lost the answer to the marking, it does both again, because marking removes nothing.
- **The archive has the way back too.** The user decided that after the rest was built.
- **A message that goes back to the inbox loses the mark first.** Otherwise the next mail program that tidies the inbox could remove it.
- **After a move Aether looks at all folders at once** and not only after 30 seconds, so the message soon shows where it is now.
- **Names of IMAP folders are decoded** (`Entw&APw-rfe` is `Entwürfe`), and a JMAP mailbox inside another shows the path.

Known limits:

- If the connection breaks between marking and removing, and the three looks still find the message, it stays in the trash with the mark. Another mail program may remove it then.
- In the profile the freed space is overwritten (`secure_delete`, checked by a test). The write-ahead log and the drive itself, such as an SSD, can keep old blocks for a while. Those are encrypted.
