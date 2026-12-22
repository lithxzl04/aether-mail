# Finding changes without QRESYNC • approved • 2026-12-22

Approved in [ADR-0012](../decisions/ADR-0012-comparison.md). It changes the [adapter contract](provider-interface.md). All three steps are done ([T37 and T38](../logs/index.md)). See [D35](../research/protocol-trials.md#d35--what-servers-without-qresync-offer) for server capabilities and [D36](../research/protocol-trials.md#d36--dovecot-without-qresync) for the Dovecot trial.

## Problem

This describes the adapter before step 1. Without QRESYNC an IMAP server does not say which messages were deleted. The adapter lists all flags of a folder at every poll and compares a digest. On any difference the whole folder is scanned again, subjects included.

- **Aether causes this itself.** Its own flag changes also change the server's flags, so every star or read mark ends in a full scan.
- **A scan blocks queued changes.** It starts with a reset, and that hands every change still waiting in the folder to the user.
- **Every poll is expensive.** 10,000 messages are about 0.4 MB per poll, or 1.2 GB a day.

This concerns more servers than those without QRESYNC. iCloud lists QRESYNC but does not confirm it as the RFC requires, so the adapter does not use it there.

|Server|After login|Way|
|---|---|---|
|Fastmail, Dovecot|QRESYNC, confirmed|1, as today|
|iCloud|QRESYNC, not confirmed. CONDSTORE|2|
|Gmail|CONDSTORE|2|
|Proton Mail Bridge, Outlook.com|neither|3|
|GMX, Yahoo|not known|whatever it lists|

## Proposal

### 1. Compare with what is stored

The adapter lists UIDs and flags once, in one command, and reads the answer as it goes. The daemon hands it the stored messages in the same order, 1,000 at a time. Side by side they show what changed: other flags, a message that is gone, or one that is not stored. Only the differences are written.

The contract gets one new answer and one new position:

```rust
enum Coverage { ..,
    /// Only a comparison can tell what else changed. `cursor` is committed with the changes, then
    /// the daemon continues with the stored messages after this ID.
    Compare { cursor: String, after: String },
}
enum Position<'a> { ..,
    /// The next stored messages, in the order of their IDs. Empty after the last one.
    Compare { cursor: &'a str, stored: &'a [(String, Marks)] },
}
```

Storage gets one read, `stored(scope, after, limit)`. **No schema change.** The existing index serves it if IDs sort in UID order, so the UID in an ID is padded to ten digits: `1700000000/0000000042`. Cursors get a new form, so each IMAP folder is scanned once more after the update. JMAP never asks for a comparison.

Rules:

1. **Nothing is deleted before the listing is complete.** Deletions wait for the server's final OK. If it listed fewer messages than it said the folder has, less those removed meanwhile, nothing is deleted and the folder reports a protocol error. An answer that was cut short must not look like an empty folder.
2. **`after` has to grow** with every window, or the daemon stops with a protocol error. So a comparison always ends.
3. **An interrupted comparison starts over.** It compares with the store itself, so a part that was already written does no harm. The digest is dropped. It described the past, and would miss a flag that was changed and then changed back after half a comparison was written.
4. **A message that is not stored** is fetched with its text.
5. At most 10,000 deletions are held. More expire the cursor, as for a QRESYNC report.

### 2. Ask only when something changed

The cursor becomes `UIDVALIDITY modseq next count compared`: how many messages are below `next`, and when the last comparison ended.

- **Way 2, CONDSTORE:** `SELECT folder (CONDSTORE)` turns it on by itself (RFC 7162 §3.1), so iCloud's missing confirmation does not matter here. The server's modseq shows whether any flag changed, and `CHANGEDSINCE` returns only those. If fewer messages are there than `count` and the new ones add up to, something was deleted and the folder is compared. An idle poll transfers no list at all. CONDSTORE alone does not promise a new modseq for a deletion, so only the count can show it.
- **Way 3, neither:** new mail and deletions are noticed at every poll, also by UIDNEXT and the count. Flags changed on other devices need a comparison, which runs every 10 minutes and right after Aether changed a flag itself.
- **Once a day, way 2 compares anyway.** One [report](https://github.com/nimbra-mail/core/issues/62) shows a server that left a changed message out. Without this, such an error would stay forever.

### 3. QRESYNC only if the server confirms it

This is what the adapter does today, and it should stay. The alternative is to believe iCloud's plain OK. One [report](https://github.com/postalsys/imapflow/issues/457) says that QRESYNC then works there. [Mailspring](https://github.com/Foundry376/Mailspring-Sync/blob/master/MailSync/SyncWorker.cpp) turned it off for iCloud, because messages were wrongly taken for deleted. Way 2 avoids the question and costs one listing per deletion. A test account at iCloud could settle it later.

## Cost

Storage time for one changed flag, measured on the user's laptop:

|Messages|Scan again|Read all stored flags|Write one change and one deletion|
|---|---|---|---|
|10,000|1.3 s|9 to 13 ms|2 ms|
|50,000|7.4 s|91 to 106 ms|5 ms|

One window of 1,000 took at most 5 ms, so a lock never waits long for it.

Transfer, estimated at 41 bytes per message:

|10,000 messages|Now|Way 2|Way 3|
|---|---|---|---|
|Idle poll|0.4 MB|only the answer to SELECT|only the answer to SELECT|
|One flag changed elsewhere|0.4 MB and all subjects|one line|0.4 MB, within 10 minutes|
|One deletion|0.4 MB and all subjects|0.4 MB|0.4 MB|
|Idle day|1.2 GB|0.4 MB|59 MB|

## Rejected

- **The UIDs in the cursor.** No contract change, but up to several hundred KB that are written with every page, and a second copy of what the store knows.
- **A scan without text**, reusing stored rows. It writes a row per message for one change, and it still blocks queued changes.
- **The adapter reads the store.** Smaller, but an adapter that never touches the store is what keeps commits in one place.
- **Asking for stored messages by ID in groups.** 50,000 messages would need 50 round trips instead of one.
- **Only the newest messages**, as Thunderbird for Android does. Older mail would keep wrong flags and deleted messages without a sign of it.
- **ESEARCH for deletions.** Much smaller than a listing where it exists, but a second way to do the same. Add it if deletions in large folders prove slow.

## Order of work

1. Comparison: contract, storage read, daemon and adapter, with way 3. The random fault test runs with it. **Done in T37.**
2. Way 2, with a scripted server that answers like iCloud. **Done in T38.**
3. A run against Dovecot on loopback, with QRESYNC off, and with CONDSTORE on and off. **Done in D36.**

Tests have to show: one changed flag writes one row and blocks no queued change, a listing that is cut short or too short deletes nothing, a comparison that stops anywhere converges, a flag changed back in between is noticed, an idle poll sends no FETCH, and a folder with old IDs is scanned once.

## Details settled while building step 1

- **A list out of order.** A server may report a change in the middle of its list. A message named that way counts as present, also if its turn is already over, and the folder is compared again at the next poll.
- **A message without a text** that the list names is asked for once per comparison. It counts as known, so it does not cause a comparison at every poll.
- **After a scan** there is always one comparison, because what changed during the scan shows nowhere else.
- **The time of the last comparison** is when it began, on the wall clock. If the clock was set back, the folder is compared.
- The daemon hands over 1,000 stored messages at a time and still commits at most 125 changes at once.

## CONDSTORE and comparisons • T38

- A scan keeps the modification sequence number from its first SELECT and counts messages as their subjects arrive. The first poll can use those two values directly. A folder without a usable modification sequence number still needs the comparison after a scan.
- If the number rises, `UID FETCH` with `CHANGEDSINCE` asks for flags below the saved UIDNEXT. The last page of flags must still check for deletions and the daily comparison, even if there is no new mail. New mail is fetched with its subject before checking the count.
- If the saved number is missing, the server reports a lower one, or the report exceeds 10,000 changes, a comparison supplies the flags. Its checkpoint waits until the comparison finishes. A move to confirmed QRESYNC from a counted position requires a scan because earlier deletions could be missing.
- A server can send `VANISHED` even without confirming QRESYNC. Only current removals below the original UIDNEXT can reduce the expected listing size. Likewise an `EXPUNGE` beyond the remaining original message count cannot account for a missing message.

## Decisions for the user

All three were approved on 2026-12-22.

1. The contract change in section 1, with padded IDs and one more scan per folder.
2. QRESYNC stays off where the server does not confirm it, so iCloud goes way 2.
3. The intervals: 10 minutes for flags in way 3, as [Mailspring](https://github.com/Foundry376/Mailspring-Sync/blob/master/MailSync/SyncWorker.cpp) does for its full check, and one comparison a day in way 2.
