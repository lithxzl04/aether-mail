# Answers the IMAP parser rejects • approved • 2026-12-23

Approved in [ADR-0013](../decisions/ADR-0013-rejected-answers.md) and done ([T39](../logs/index.md)). Evidence is in [D37](../research/protocol-trials.md#d37--answers-the-parser-rejects) and [D38](../research/protocol-trials.md#d38--the-subject-header-against-dovecot). It changes only the [IMAP adapter](../../crates/daemon/src/mailbox/imap.rs) and adds one rule to the [adapter contract](provider-interface.md). No schema change and no new dependency.

## Problem

This describes the adapter before the change. One answer that the parser rejects stops its folder. Every poll reads the same answer again and fails again, so the folder stays stuck until the message is gone. Real servers send such answers, iCloud, Proton Mail Bridge and Zoho among them.

After a rejected answer the library continues correctly with the next one, and it hands over the rejected bytes. So Aether can step over one. It must not do that silently, or a message is missing and nobody knows.

## Design

### 1. Ask for the header, not for ENVELOPE

`ENVELOPE` makes the server take the header apart and write it down again, all addresses included. iCloud and Proton Mail Bridge are both reported to get that wrong. The adapter only uses the subject, so it asks for that:

```
UID FETCH 1:9 (UID FLAGS BODY.PEEK[HEADER.FIELDS (SUBJECT)]<0.4096>)
```

- **The text comes with its length in front.** Raw UTF-8, quotes and brackets in it then do no harm.
- **It is safer.** If a server puts a subject with a line break in quotes, the rest of the subject looks like a new answer. A sender could write `* 5 EXPUNGE` there. With a length in front that cannot happen. This has to come before stepping over anything.
- **It costs less.** Dovecot was not slower and sent about a quarter of the bytes.
- The adapter takes the line apart itself: it removes the name, joins folded lines and cuts at 4 KiB. Encoded words stay encoded, as today.

Sender and date can later come from the same request. K-9 and neomutt read their message lists this way. They do since [T50](../logs/index.md): the request asks for `INTERNALDATE` and `HEADER.FIELDS (FROM SUBJECT)` up to 8 KiB, and [mail-parser](../decisions/ADR-0022-message-text.md) reads the header instead of the adapter.

### 2. Read UID and flags from a rejected answer

What is left are mostly flags. Zoho allows a tag called `(!)`, which IMAP does not. A small reader goes through the rejected bytes from the start and knows only `UID`, `FLAGS`, `MODSEQ`, `INTERNALDATE` and a header with its length. It stops at anything else.

A wrong UID is worse than none. In a comparison, the real message would count as deleted. So the UID counts only if

- it stands before the flags, or
- everything up to the closing bracket was understood, and nothing came twice.

If it does not count, or if a header comes without its length, the folder stops with `protocol`, as today, and nothing is deleted.

Flags count only if the list is followed by a known item or by the end. A stray bracket, as in `FLAGS (a) \Seen)`, can end the list too early. Aether would then take the removal of `\Seen` for confirmed. An unknown item right after the flags makes them unreadable too.

|Rejected answer in|Result|
|---|---|
|new messages|stored with its subject if that can be read, otherwise with a placeholder|
|a list or a report of flags|used like any other. Flags that cannot be read stay as they are stored|
|the answer to Aether's own change|used to confirm it|

An odd flag is stored as the server writes it. Aether cannot set or clear it, because the command could not be written correctly.

`* FLAGS` in the answer to SELECT is stepped over too. It names every flag in the folder, so one odd flag would stop the folder there, and the adapter does not use it.

### 3. No message is left out

- **The placeholder** is the text `(Aether could not read this message)`, stored as the subject. It keeps the message's flags, and changes to them work as for any other message.
- **A comparison that finds a message which the server then does not send** also stores a placeholder. Before, it was only counted. A later change of its flags then caused a full scan, which hands queued changes to the user.

New rule for the contract: a message that the server names but the adapter cannot read is stored with a placeholder, never left out.

## Limits

- A message that an older version only counted has no placeholder yet. Its next flag change still causes one full scan.
- A new message whose flags cannot be read shows as unread until a later report or comparison names readable flags.
- A placeholder stays until the folder is scanned again. Once Aether reads whole messages, opening it can replace it.
- With QRESYNC, a message that the server never sends at all is not noticed, because nothing counts the messages there.
- A folder name that the parser rejects still stops the account. No report shows a server that does this.
- A rejected answer that is neither FETCH nor `* FLAGS` still stops the folder. A lost `VANISHED` would hide deletions.

## Rejected

- **Only step over, and keep ENVELOPE.** Less to change, but more placeholders, and a subject could pass for an answer on a broken server.
- **Ask again for each message by itself.** Others do this. It needs one round trip per suspect, and the reported flags from Zoho can be read without it.
- **Search the bytes for `UID`.** [Mailcrane](https://github.com/mailcrane/mailcrane/issues/1994) found that this can take a flag for the UID and drop the wrong message.
- **Correct the parser upstream.** Worth reporting, but there will always be another server.
- **A column that marks a placeholder.** Needs a schema change. The message list will need new columns for sender and date anyway, and it can be added then.

## Order of work

All steps are done.

1. Ask for the header instead of ENVELOPE.
2. Step over rejected answers, with placeholders. The random test server then also sends answers that the parser rejects.
3. A run against Dovecot, and the reported answers from Zoho, iCloud and Proton as scripted cases.

The tests show: one rejected answer stops nothing and its message is visible, a misleading answer never moves or deletes another message, a changed flag on a placeholder causes no scan, and an answer without a readable UID deletes nothing.
