# Writing mail • 2026-12-24

Approved as recommended ([ADR-0026](../decisions/ADR-0026-writing-mail.md)). It adds the missing half of backlog J: new mail, replies, forwarding, drafts and a view of what is being sent. The queue behind it is [done](submission.md) and stays as it is. It needs three small packages, a new profile version (v10) and new questions on [mail.sock](ipc.md#mailsock).

## Problem

Aether can send, but nothing gives it a message to send. Four things make this harder than a text field and a button:

- **A sent mail cannot be taken back,** and a lost draft cannot be fetched again. All other mail is a copy of what the server has.
- **Aether does not store what a reply needs:** the Message-ID, `References`, `Reply-To`, `To` and `Cc` of the mail that is answered.
- **Over IMAP nobody files the sent copy.** Some providers do it themselves, some do not ([V6](../research/providers.md#v6--who-files-the-sent-copy--2026-12-24)).
- **Parts of a reply come from a stranger.** One of two builders let such a part add a `Bcc` to our own mail ([D50](../research/protocol-trials.md#d50--building-a-message)).

## Proposal

### 1. What the user sees

|Key|Where|Does|
|---|---|---|
|`c`|list, message|new mail|
|`r`, `Shift+R`|list, message|reply, reply to all|
|`f`|list, message|forward|
|`Ctrl+Enter`|writing|send|
|`Escape`|writing|back, the draft stays|
|`z`|list, message|takes the last mail back within 10 seconds, as with moves|

All of them have a button too. The page for writing has the account, `To`, `Cc`, `Bcc`, the subject, the text and the attached files. The page with the mailboxes gets two more lines: **Drafts here** and **Outbox**.

The outbox shows every mail that has not reached everybody, and why. Where it is unclear whether a mail arrived, the user decides: it did, give up, or send again, with the warning that it may arrive twice ([ADR-0007](../decisions/ADR-0007-outgoing-mail.md)).

### 2. Drafts

**Only on this computer, in the encrypted profile** (recommended). One second after the last key the window hands the draft to the daemon, and says "saved" only once it is stored. A lock or a crash costs that last second at most.

**Also on the server** would show them on the phone. But IMAP cannot change a message: every version is a new one, and the old one has to be deleted. With Gmail they reportedly pile up. It can be added later, for example once when a draft is closed.

What "only here" costs: a broken disk takes the drafts with it, and removing an account deletes its drafts. The window says so before it removes one.

If a draft is open in two windows, the second one to save gets its own copy. Neither text is lost.

### 3. Who does what

- **The window** has the text field and reads the files to attach. It hands them over in pieces, the opposite way of [saving](saving-attachments.md). So no program can ask the daemon to read a file.
- **The daemon** stores the draft, builds the message and puts it into the outbox, in one step. The draft is deleted only after every recipient was accepted. If a server refuses the mail, it can be corrected and sent again.
- **The limit** is 50 MiB for the finished message, which is about 36 MB of files. Many providers allow less, and then the outbox says that it is too large.

### 4. The message

- **Plain text only.** No HTML and no signature yet.
- **A paragraph is one line,** and the programs that show it wrap it to their width. Lines cut at 72 characters look ragged on a phone. `format=flowed` would solve both, but Gmail and Outlook reportedly ignore it. The price: in some mailing lists and terminals long lines are unusual.
- **A reply** has the cursor on top and the old text below, with `> `. **A forwarded mail** is copied as text, with its sender, date and subject above. Its attachments come from the server.
- **The builder of `lettre`,** which already sends our mail. It adds `email-encoding`, `mime` and `quoted_printable`. `mail-builder` would add only one package, but it wrote a stranger's ID unchecked, and `cargo audit` does not know its security notices.
- **Nothing about the computer:** the Message-ID is random and ends in the domain of the address. No program name, and the time is in UTC.
- **The name of the sender** is new. The page with the accounts gets a field for it. If it is empty, the address stands alone.

### 5. What a reply takes from the other mail

- **To:** `Reply-To`, or else `From`. Reply to all adds `To` and `Cc`, without our own address and without doubles.
- **IDs** count only if they are plain ASCII without spaces, `<`, `>` and control signs, and not too long. Others are left out. Of a long list, the first and the newest stay.
- **Where they come from:** IMAP sends them already with the beginning of every message, and JMAP needs to be asked for six more fields. For mail that is here already they are fetched with the first reply. Without a connection the reply can still be written and sent later. It then goes to `From` and may stand outside the conversation, and the window says so.

### 6. Sending

- **10 seconds to take it back,** the same as for moves. Apple Mail has 10, Gmail 5 to 30. If the clock is set back meanwhile, the 10 seconds begin again, and a later attempt waits for 16 hours at most ([T91](../logs/index.md#t91--the-rest-of-the-audit)).
- **A lock in these 10 seconds** holds the mail until the next unlock. The window then says that it is still waiting.
- **Only `serve --sync` sends.** Today the daemon starts its task for SMTP without it too. That did no harm, because nothing could queue a mail. It has to change before anything can.

### 7. The copy in Sent

JMAP does it already. For IMAP there is one switch per account. It is off for Gmail and Microsoft, whose servers file the copy, and on for all others. Fastmail has its own setting for this, so there the user has to look once.

The copy is stored in the outbox until the server has it. If the answer gets lost, Aether looks for its Message-ID in the folder before it tries again, and gives up after three attempts with a message. No folder for sent mail, or more than one: no copy, and the window says so.

### 8. Who may send

**Any program of the user while Aether is unlocked** (recommended), as with every change so far ([ADR-0018](../decisions/ADR-0018-reading-mail.md), [ADR-0021](../decisions/ADR-0021-deleting-for-good.md)). This is the most serious of these permissions: a harmful program could write in the user's name, and after 10 seconds nobody can take it back.

**The passphrase once per window** sounds safer, but does little against a program that is made for it. On dwl and other wlroots desktops any program can press keys in an open window, and our own trials do just that. It would only stop programs that talk to the socket.

What helps either way: every sent mail is in the outbox first and in Sent afterwards.

### 9. Attaching a file

The desktop's own dialog refuses Aether's window ([G5](../research/gui-frameworks.md#g5--opening-links-and-saving-files-from-the-locked-down-window--2026-12-24)).

- **A line for the path,** with `Tab` to complete it (recommended). It works for certain and fits the keyboard.
- **GTK's own dialog** would be easier with the mouse. It needs a debugging switch for the whole window and was never tried.

Step 4 tries dragging a file into the window too, and keeps it if it works.

## What it cannot protect

- **A mail in the outbox leaves** when its time comes, also if the window is closed.
- **`Bcc` is not in the sent copy.** After the outbox is done with a mail, Aether cannot say any more who got one.
- **The text field's memory** can be swapped out like that of every program.

## Not part of this

- **An external editor.** Since 2026-12-29 there is [one](external-editor.md#built). What follows was the state before. [PROJECT](../../PROJECT.md) asks for it, so it comes, but with a proposal of its own after step 4. It is the one part that puts a draft on the disk in the open: Neovim as it is kept the text in its own files in three of three trials, and with the right switches in none ([G6](../research/gui-frameworks.md#g6--what-an-editor-leaves-of-a-draft--2026-12-24)). What happens to an open editor at a lock is not solved either.
- Suggestions for addresses, further sender addresses of an account, `mailto:` links, a spell checker, HTML, signing and encrypting.
- **Sending from the Gmail account by an agent.** This changed on 2026-12-26: it may send to itself ([ADR-0024](../decisions/ADR-0024-first-hosted-account.md#changed-on-2026-12-26-the-same-account-for-changes-too)), and that worked ([D53](../research/protocol-trials.md#d53--changes-and-sending-at-gmail)).

## The questions

1. **Drafts:** only on this computer (recommended), or also on the server?
2. **Who may send?** Any program of the user (recommended), or the passphrase once per window?
3. **Attaching:** a line for the path (recommended), or try GTK's own dialog?
4. **The builder of `lettre`** with its three packages: may it be added?

The profile changes to v10 as it did for v9. An older Aether then refuses it, and the copy of the old one is kept for 7 days ([ADR-0014](../decisions/ADR-0014-migration-copy.md)).

## Order of work

Each step is committed on its own and usable for the next one.

1. **Storage:** v10 with drafts, their files, what a reply needs, the sender's name and the state of the sent copy. Crash tests between every two steps from draft to outbox.
2. **Daemon:** the new questions, building the message, `--sync` for sending, and the sent copy over IMAP. Tests with hostile IDs, names and file names.
3. **Window:** writing, replying, drafts, the outbox and taking back.
4. **Attachments** and forwarding.
5. **A check** with Dovecot and Stalwart: crash, lock and a broken connection at every point, and each mail arrives exactly once or is shown as unclear.

## Built

1. **Storage** is done: schema v10.
2. **Daemon** is done: the questions are in [ipc.md](ipc.md#mailsock). Found on the way: a mail that everybody has could be made a draft again, without anybody to send it to. That is refused now.
3. **Window** is done, checked with the real window and local servers ([T60](../logs/index.md)):
   - **Autosave** begins one second after the first key that is not stored yet, not after the last one. Who types without a pause would otherwise never be saved.
   - **A lock with `Ctrl+L`** and closing the window store the last second too. If that fails, the lock happens anyway, and the window stays open once and says so.
   - **`Ctrl+Shift+D`** throws away what is being written, and `d` does so on the page with the drafts. `z` brings it back within 10 seconds.
   - **An empty draft** disappears when its page is left.
   - **In the outbox** `l` makes a mail a draft again, `y` says that it arrived, `r` sends it again and `d` gives it up. Giving up deletes the only text, so it needs the key twice, as does sending again what may have arrived.
   - **A mail that was partly delivered** keeps only the others as recipients when it becomes a draft again.
   - **After eight attempts** Aether stops, and the outbox says so. The daemon had not told this before.
4. **Attachments** are done, checked in the same way ([T60](../logs/index.md)):
   - **`Ctrl+O`** or **Attach** opens a local file picker. Open a folder with a double-click or `Enter`, use **Up** to go back, and choose **Attach selected** to add one or more files. The picker starts in the home folder. `Escape` cancels it and `Ctrl+L` locks Aether. A lock closes the picker.
   - **Type a path** opens the path field. `Tab` completes it, `Enter` attaches, and `Escape` closes only the field. `Shift+Tab` moves focus out of it. A path without `/` or `~` in front begins in the home folder. Use the path field for hidden files.
   - **Dragging files in** works too, onto the whole page, and is kept.
   - **Only ordinary files** are read. A pipe or a device would never end.
   - **All files of a mail together** can have 36.7 MB. A file is read in pieces and goes to the daemon over a connection of its own, so typing is not held up. Its button removes it again.
   - **Forwarding** asks the server for all files of the message. They pass through the memory of the window, never over the disk. If one is missing or damaged, it is left out, and the page says so until it is closed.
   - **Send waits for attachments** from the moment a path check or attachment starts. **Stop** ends an attachment in progress, as does leaving the page. What is there of the file is removed. After a lock it stays as "not complete" and has to be removed by hand before the mail can be sent.
5. **The check** is done ([D51](../research/protocol-trials.md#d51--sending-while-things-break), [T60](../logs/index.md)). 58 times a connection broke, the daemon was killed or Aether was locked, at every point between the first greeting and the copy in Sent. No mail arrived twice, none was lost without a word, and no copy was there twice.

What to know about it:

- **"Unclear" is common after a crash.** If the end of a mail was sent and no answer came, Aether cannot know whether it arrived. In the trial 7 of 16 had. SMTP offers no way to ask.
- **A mail that did not leave** is tried again after 15 minutes, or at once with `r` in the outbox.
- **A copy is given up after three tries,** and the outbox says so.
- **Sending over JMAP can leave drafts behind** in the server's folder for drafts, one for each try that broke ([ADR-0007](../decisions/ADR-0007-outgoing-mail.md#drafts-over-jmap--2026-12-22)).
- **An answer to what was just sent** shows after a second or two, since [Aether listens for new mail](new-mail.md#built).
- **Forwarding without a server** waits up to 70 seconds for the files, then says that they are missing. "Stop" ends it earlier.
