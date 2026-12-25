# Saving attachments • 2026-12-24

Approved as recommended ([ADR-0023](../decisions/ADR-0023-saving-attachments.md)). All four steps are [built](#built). It follows [the text of a message](message-text.md), which lists attachments and never downloads them ([ADR-0022](../decisions/ADR-0022-message-text.md)). It adds to the [adapter contract](provider-interface.md) and to [mail.sock](ipc.md#mailsock). No new package and no new profile version are expected.

## Problem

An open message shows the names of its attachments, and nothing can be done with them. Three things make this harder than it looks:

- **Over IMAP Aether knows only the beginning of a message.** Of two photos it lists the first, and says "maybe more".
- **The window cannot show a normal save dialog.** The desktop's own refuses it, because the window hides its memory from other programs ([G5](../research/gui-frameworks.md#g5--opening-links-and-saving-files-from-the-locked-down-window--2026-12-24)).
- **The name and the content come from the sender,** and a file on the disk is no longer protected by Aether.

## Proposal

### 1. What the user sees

`a` in an open message shows its attachments as a list, with name, type and size. `j` and `k` choose, `Enter` saves the chosen one, `Shift+A` saves all, `q` goes back. The bottom line shows how far it is, then `Saved as ~/Downloads/report.pdf`. `x` stops it. Reading goes on meanwhile, also in other messages.

When the list opens, Aether asks the server for what is missing in it. Until that is there, the list shows what is known.

### 2. Where the file goes

**Into the download folder of the desktop, without a question** (recommended). Nothing is ever overwritten: a second `report.pdf` becomes `report (2).pdf`. A dialog would need one of these:

- **GTK's own dialog** instead of the desktop's. It needs a debugging switch of GTK (`GDK_DEBUG=no-portals`) for the whole window. Not tried.
- **A line to type the path.** It works everywhere, but takes more keys for every file. It can be added later.

Giving the window what the desktop's dialog asks for is no option: other programs could then read its memory (tried, see G5).

### 3. Who writes it

**The daemon fetches, the window writes** (recommended). The daemon has the network and the login, but no reason to touch the user's files. The window has the user's files, but no network. The daemon hands the content over `mail.sock` in pieces of at most 1000 KiB, so neither of them ever holds a whole file.

If the daemon wrote the file, any program could ask it to put files on the disk.

### 4. Getting it from the server

One piece at a time. Between two pieces a change of the user goes first, and the lists are brought up to date when that is due. So a long download never holds back an archive or a star. If the connection breaks, it goes on at the same place, and gives up after four failures.

- **IMAP:** by the number of the part, which Aether works out from the first 256 KiB. It asks for the header of the next number to find what lies behind a long attachment. In the trial 29 of 29 files arrived unchanged ([D46](../research/protocol-trials.md#d46--fetching-one-attachment-over-imap)). The server's own list of the parts (`BODYSTRUCTURE`) is not used, because our library rejects it as soon as one name in it is written wrongly.
- **JMAP:** with `Blob/get` ([RFC 9404](https://www.rfc-editor.org/rfc/rfc9404.html#section-4.2)) where the account offers it. It gives pieces through the same address as everything else, so the login goes nowhere new. It worked with Stalwart ([D47](../research/protocol-trials.md#d47--attachments-over-jmap)).

**Fastmail is the exception.** It reportedly refuses `Blob/get` to an API token, and its download address is on `fastmailusercontent.com`. The [rule for the login](connections.md#jmap-discovery-and-login) allows only the account's own host and what is below it, so there would be no attachments at all.

- **Allow this one domain** (recommended): only for accounts at `fastmail.com`, written into the code, with HTTPS on the usual port, and without following a redirect. The domain belongs to the same provider, which has the login already, and other programs send it there too. What it costs: one more place that sees the token.
- **No exception.** Attachments of a Fastmail account then need IMAP with an app password, or wait for OAuth, which reportedly gets `Blob/get`.
- **Any address that the server names,** as most programs do. Simplest, but then one wrong answer can send the login anywhere.

Such a download is one long answer and not made of pieces. Aether reads it bit by bit and does other work in between. If it breaks, it starts again.

### 5. What protects the user

- **The name** loses everything that could leave the folder, hide the file or fool the eye: `/`, dots at the start, control signs and signs that turn the direction of writing. It is cut to 200 bytes and keeps its ending. Without a name it is `attachment`.
- **An unfinished file never has the real name.** It is written beside it as a hidden file and renamed when it is complete. If it is stopped, fails or Aether is locked, it is deleted. After a crash a hidden rest can stay.
- **It cannot be started.** The file is readable and writable for the user only, and not executable.
- **Nothing is opened,** and no preview is made.
- **A limit:** never more than the server said the whole message has.
- **A damaged file** is saved as far as it can be read, and the window says so. IMAP has no checksum, so only gaps and wrong signs are noticed.

### 6. What Aether cannot protect

- **The saved file is not encrypted** and stays after a lock. That is what saving means, but it is the first time that Aether puts mail on the disk in the open.
- **Any program of the user can fetch attachments** over `mail.sock` while Aether is unlocked, as it can read all mail ([ADR-0018](../decisions/ADR-0018-reading-mail.md)). New is that this causes traffic.
- **What is in the file.** Aether does not look for viruses.

### 7. Not part of this

- **Opening a file.** The desktop's way is refused as above, and a program started by the window has no network. That needs a design together with opening links.
- **Pictures inside a mail** (`cid:`). They use the same way from the server, but would have to be fetched without a key, which ADR-0022 excludes. They get a short proposal of their own after this.
- **Keeping attachments** for reading offline or for the search.

## The questions

1. **Where to?** The download folder without a question (recommended), or a line to type the path.
2. **Who writes the file?** The window (recommended), or the daemon.
3. **Fastmail's download domain:** allow it for Fastmail accounts only (recommended), or no exception.

## Order of work

1. Both adapters: the whole list of attachments, and one piece of one of them. Tests with scripted servers, also with numbers that do not exist and connections that break.
2. The daemon and `mail.sock`: pieces between the other work, stopping, a lock in the middle.
3. The window: the list, the file, its name and the messages. Tests for names and for files that already exist.
4. A check against Dovecot and Stalwart, with broken connections and long files.

## Built

2026-12-24 • [T57](../logs/index.md), tried with Dovecot and Stalwart in [D48](../research/protocol-trials.md#d48--saving-attachments-at-dovecot-and-stalwart). The code is in [text.rs](../../crates/daemon/src/mailbox/text.rs), both adapters, [reading.rs](../../crates/daemon/src/reading.rs) and [saving.rs](../../crates/window/src/saving.rs).

What the proposal did not say:

- **No state in the daemon.** A piece of base64 ends after a whole group of four signs, and quoted-printable after a whole line. So the place in the encoded text is all that the next piece needs, and the window keeps it. A download goes on after a broken connection, also if the daemon connected anew.
- **The content is not inside the JSON,** but follows it as it is. As base64 it would be a third longer and need one more package.
- **A request for a file takes turns.** Order in the account's task: changes, then an opened message, then one request for a file, then eight texts.
- **The window tries again,** four times for a broken connection. The daemon answers after 70 seconds at the latest, also if the server does not.
- **More than one file:** they wait in line, also from different messages. Closing the window or a lock stops all of them and deletes the unfinished one.
- **Pictures between the texts are attachments too.** The parser and JMAP leave them out, and the first list of a phone's mail was therefore empty. Now everything counts that is not shown as text. The list above an open message has them as well, for mail that is fetched from now on.
- **A damaged file** is one with gaps or wrong signs, with another length than the list said, or with nothing in it although its length was unknown. The last one is how Dovecot answers for a part that does not exist.
- **Gmail refuses to tell about a part that does not exist** (`NO`), where Dovecot sends nothing. Until 46606c7 Aether took that for a broken connection, and the list of a long mail never came ([D53](../research/protocol-trials.md#d53--changes-and-sending-at-gmail)). A refusal with a code that only holds for now still counts as one.
- **At Fastmail's kind of server** the window's pieces are cut out of one long answer that the daemon keeps open between them. After a break it starts again and skips what is there already. A download that nobody asks for any more is dropped.

Limits:

- **After a crash** or a killed window, a hidden `.aether-….part` stays in the download folder. Nothing cleans it up.
- **A file system without `RENAME_NOREPLACE`,** such as NFS, refuses the last step. The window then says that the file cannot be saved.
- **One request for each part behind a long one,** because the next number has to be asked for.
- **A mail without its last line at Stalwart:** its last attachment comes as undecoded base64. The server says so about its length too, so Aether cannot see it. Over IMAP it is right.
- **Fastmail was never tried,** only a server that offers no `Blob/get`. The rule for its domain has a test of its own.
- **Mail that was fetched before** keeps its old list above the text. The page with the attachments asks the server and is complete.
