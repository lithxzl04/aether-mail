# The text of a message • approved • 2026-12-23

Approved in [ADR-0022](../decisions/ADR-0022-message-text.md) as recommended. All of the [order of work](#order-of-work) is done. It comes before [HTML mail](user-interface.md#2-html-mail-in-webkitgtk-and-a-window-without-a-network), which needs the same data. It adds a package, changes the profile (schema v9) and the [adapter contract](provider-interface.md), and adds to [mail.sock](ipc.md#mailsock).

## Problem

Only the invented accounts have mail that can be read. From a real server Aether fetches too little:

|Server|Fetched now|Missing|
|---|---|---|
|IMAP|subject, still encoded (`=?utf-8?q?…?=`), before step 1|sender, time, text|
|JMAP|sender, subject, time and a short preview|text|

So an IMAP message would open empty, and all of them sort last because they have no time.

## Proposal

### 1. In two steps

1. **The list first.** With each new IMAP message come the sender, the subject and the time the server received it. That is small and fills the inbox quickly.
2. **Then the text,** in the background, newest first. A message that is opened before its text is there goes to the front.

Changes of the user go before both, so a long download never holds back an archive or a star.

### 2. Without downloading attachments

- **JMAP** servers take the mail apart themselves. Aether asks for the text parts and the list of attachments.
- **IMAP** gives any piece of a message. Aether asks for the first 256 KiB. The text nearly always comes before the attachments, and the parser can read a message that was cut off ([D45](../research/protocol-trials.md#d45--parsers-for-message-text)).

If the text itself was cut, the window says so, and opening the message fetches more. The other way is to ask the server for the structure first and then for the right piece. That downloads less, but it needs two requests for each message, and the structure carries file names in the same form as `ENVELOPE`, whose answers our IMAP library rejects when a server gets them wrong ([D37](../research/protocol-trials.md#d37--answers-the-parser-rejects)). Structure answers themselves were not tried.

Attachments are listed with name, type and size. Since [T57](../logs/index.md) they can be [saved](saving-attachments.md), and pictures that stand between the texts are listed too. Before, a mail with photos in its text did not name them, because the parser and JMAP count them as text.

#### Fetching in detail

Built in step 3 ([mailbox.rs](../../crates/daemon/src/mailbox.rs), [text.rs](../../crates/daemon/src/mailbox/text.rs)).

- **When:** after a round has brought all lists up to date, until the next round is due. Eight messages at a time, newest first, one folder after the other. Before each eight, a change of the user goes first.
- **A message that the server fails at** must not block the others. If a request for eight fails, each of them is asked for alone. After four failures a message waits for the next unlock, and after 20 such messages the whole folder does. Only this session remembers that, because a bad connection can look the same.
- **A message that the parser fails at,** or of which the server has nothing, is marked in the profile and not fetched again by itself.
- **What is stored:** at most 1 MiB of text, 1 MiB of HTML and 100 attachments of a message. Signs that have no place in a text, such as NUL, become spaces.
- **"Cut off" means the text,** not the message. If the 256 KiB end inside an attachment, the text is complete. That attachment then has no size, and the window says that more may follow.
- **The window is not told** about each text, because no list shows them.

#### An opened message

Built in step 4 ([mail.sock](ipc.md#mailsock), [window.rs](../../crates/window/src/window.rs)).

- **The window shows what is there,** with a line above the text if it is not here yet, cut off or not readable. If it is not here yet or cut off, the window asks for more with `fetch`.
- **The daemon fetches it next,** up to 1000 KiB, which is just below the longest answer the IMAP adapter takes. The last opened message comes first, and at most eight wait. Then the window is told and adds the rest below, so whoever reads already stays at the same line.
- **At most once per session** for a message that stays cut off, so that opening it again does not download 1 MiB each time. After a failure it is tried like any other, and opening it again gives it one more try.

**Limits:**

- **Traffic over IMAP.** A message with a large attachment costs 256 KiB, even if its text is one line. A mailbox with 10,000 of them would download 2.5 GB once. Asking for less first, or for the structure, would save most of it. To be decided with numbers from the first test account.
- **An attachment before the text** hides the text if it is longer than 256 KiB, or 1000 KiB in an opened message.
- **What is longer than 1000 KiB** can only be read up to there.
- **"Next" means after the request that is under way,** which can be up to 2 MiB, and after the lists. A message that is opened during a long first scan waits for the end of it.
- **The HTML of an older message** is fetched again when it is opened with HTML switched on ([T55](../logs/index.md)). Until it arrives, its text shows.
- **On a bad connection** some messages are given up although nothing is wrong with them. With 20 broken connections in a row, that happened to 1 or 2 of 301. Their text comes when they are opened, or after the next unlock. Until then the search does not find it.
- **Nothing says how much is left to fetch,** and no setting turns it off, for example on a phone's connection.

### 3. How much is kept

[PROJECT.md](../../PROJECT.md) asks for offline reading and full-text search. The plain text of a message is small. The HTML version can be many times larger, and SQLCipher does not compress.

- **The text of all mail, and the HTML of the last 90 days** (recommended). Search covers everything, and every message can be read offline. An older one shows its plain text until its HTML is fetched again, which happens when it is opened.
- **Text and HTML of everything.** Everything looks complete offline. The profile grows by the most.
- **Only what was opened.** Smallest, but search misses most mail, and without a network most mail stays closed.

How many bytes this means for a real mailbox is not measured. The first test account will show it. The number of days is one constant in the code.

### 4. The parser

**`mail-parser` 1.0.6**, with `full_encoding` for Japanese and Chinese mail. Compared with `mailparse` 0.19.0, the other maintained library with a permissive license:

||`mail-parser`|`mailparse`|
|---|---|---|
|New packages for Aether|7|9|
|Chooses the text, HTML and attachments|yes|no, Aether would|
|Turns HTML into text|yes|no|
|Damaged base64|keeps what is readable|error|
|UTF-8 without a label|read correctly|garbled|
|Old Latin-1 without a label|two signs lost|read correctly|
|About 1.6 to 1.8 million randomly damaged messages|no crash|no crash|
|Slowest of 30 hostile 1 MiB messages|36 ms|278 ms|
|Own `unsafe` code|yes, in the fast scanners|none|

`eml-codec` is under the GPL and does not decode bodies. `gmime` was last released in 2021.

**What speaks against it:**

- **It is young.** Version 1.0 is a rewrite from October 2026, with six more releases since, and one owner on crates.io.
- **It had two security notices in December,** both fixed: [memory without a limit](https://github.com/stalwartlabs/mail-parser/security/advisories/GHSA-72fm-9jm7-q5w8) in 1.0.6 and [wrong sender addresses](https://github.com/stalwartlabs/mail-parser/security/advisories/GHSA-45x7-vp69-723h) in 1.0.5. Neither is in the RustSec database, so **`cargo audit` does not report them.** Its notices have to be read at every update.
- **A mistake in `unsafe` code would happen in the daemon,** which holds the key to the profile.

I still recommend it, because with the other one Aether would have to write the choice of the parts, the attachments and the conversion of HTML itself, also for hostile input.

**Limits around it:** at most 1 MiB of input, on a thread of its own, so it holds up neither the network nor the storage. If it panics, that message is marked as unreadable and is not tried again. A parser in a process of its own without the key would be safer. It would be a third program to start, watch and lock, so I would only build it if the parser causes trouble.

### 5. The profile

Schema v9 keeps the text apart from what the list needs, so a full scan does not throw it away. As with v8, accounts, waiting changes and outgoing mail stay, and **synced mail is deleted and fetched again,** because IMAP mail has no sender and no time in v8.

**In detail** (built in step 2, [content.rs](../../crates/storage/src/content.rs) and [mail.sql](../../crates/storage/src/mail.sql)):

- **A table of its own for fetched texts,** named by account, folder and the server's ID. The row of a message can be replaced in a full scan, and today its text goes with it. With real mail every such scan would download everything again.
- **What is still missing** is marked on the message, with an index over only those. So finding the newest one without a text costs the same in a small and in a large mailbox, and nothing once all are there.
- **A text goes with its message.** When the last row of a message is deleted, a trigger deletes the text and its search entries, as today.
- **Search covers both:** the subject from the start, and sender, subject and text once it was fetched.
- **HTML goes after 90 days,** in the same small turns that remove old rows today. The time counts from when the server received the mail, or from when it was last fetched for reading.
- **The old profile is kept for 7 days** as `profile.v8.db`, under the rules of [ADR-0014](../decisions/ADR-0014-migration-copy.md): it goes at once when an account is removed or its password changes, and mail that was waiting in it is never sent by itself. Moves and deletions that were waiting are given up in the copy, which version 6 and 7 did not have: the user may take one back before going back to the copy. Version 8 had no such copy ([ADR-0018](../decisions/ADR-0018-reading-mail.md)).

### 6. Not part of this

Showing HTML, saving attachments, and conversations. The first two were built later ([HTML](user-interface.md#html-mail), [attachments](saving-attachments.md)).

## The questions, all answered with yes

1. Use `mail-parser` 1.0.6?
2. Keep the text of all mail and the HTML of the last 90 days?
3. Change the profile to v9 and fetch synced mail again?

## Order of work

1. IMAP: sender, decoded subject and time in the list. Done ([T50](../logs/index.md)).
2. Schema v9 with the migration, and the queue for texts. Done ([T51](../logs/index.md)).
3. Fetching and parsing with both adapters, and search over the text. Done ([T52](../logs/index.md)).
4. `mail.sock` and the window: the text, "cut off", "not here yet" and the list of attachments. Done ([T53](../logs/index.md)).
5. A check against Dovecot and Stalwart, with damaged mail and broken connections. Done ([T54](../logs/index.md)).
