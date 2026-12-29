# Adapter contract (backlog C) • approved • 2026-12-22

Approved in [ADR-0009](../decisions/ADR-0009-adapter-contract.md) and amended in [ADR-0010](../decisions/ADR-0010-refused-changes.md) , [ADR-0012](../decisions/ADR-0012-comparison.md) [ADR-0013](../decisions/ADR-0013-rejected-answers.md) and [ADR-0030](../decisions/ADR-0030-folder-turns.md). Storage and the daemon sync task are implemented ([T26 and T27](../logs/index.md)). The daemon uses synthetic mailboxes, and with `--sync` also the [IMAP and JMAP servers of stored accounts](connections.md#accounts-in-a-session). Evidence includes [protocol trials](../research/protocol-trials.md), [provider study](../research/providers.md) and [storage behaviour](sync-engine.md#storage-behavior--2026-12-22). The contract covers mail over JMAP and IMAP. Gmail and Graph are untested. Calendars get their own contract in backlog K.

## Who owns what

|Adapter|Daemon (core, storage thread, account task)|
|---|---|
|Wire format, TLS, login, server limits, request size|When to call, retries and backoff|
|Turning server state into pages of decoded changes|Checkpoints, generations and the commit|
|Encoding and decoding its own cursors and tokens|Storing them as opaque strings|
|Saying what is known about the outcome of a write|What an unknown outcome means for the queue|
|Reporting a server's pause|Holding the whole login back, across restarts|

An adapter never touches the store and never retries on its own. The one exception is D18: after a changed JMAP session it may rediscover and repeat a read once.

## Reads

The code is [mailbox.rs](../../crates/daemon/src/mailbox.rs). In short:

```rust
trait Mailbox: Send + 'static {
    async fn folders(&mut self) -> Result<Vec<String>, Failure>;
    async fn mailboxes(&mut self, folder: &str) -> Result<Vec<Place>, Failure>;
    async fn page(&mut self, folder: &str, from: Position<'_>, limit: usize)
        -> Result<Batch, Failure>;
    async fn write(&mut self, folder: &str, change: &Mutation) -> Written;
    async fn relocate(&mut self, folder: &str, wish: &Move) -> Written;
    async fn relocated(&mut self, folder: &str, wish: &Move) -> Result<bool, Failure>;
    async fn observe(&mut self, folder: &str, id: &str) -> Result<Option<Marks>, Failure>;
    async fn bodies(&mut self, folder: &str, ids: &[String], limit: u32) -> Result<Vec<(String, Body)>, Failure>;
    async fn listen(&mut self, stop: Pin<&mut impl Future<Output = ()>>) -> Result<Option<String>, Failure>;
    fn disconnect(&mut self);
}
```

A folder is the string the adapter needs to find it again. `mailboxes` names what is inside it: only itself in IMAP, and the mailboxes of the account in JMAP ([ADR-0018](../decisions/ADR-0018-reading-mail.md)). An adapter may return none if nothing is new. `content` is left out until message bodies on demand have a design.

An `Item` is a message with its text, its envelope (sender, subject and time received) and its marks (flags and mailboxes), new marks for a stored message, or a deletion. In a delta an adapter sends marks alone for a message that existed at the cursor, so it need not fetch the text again. JMAP lists created and updated IDs apart, and in IMAP new messages are the UIDs from the cursor's UIDNEXT on. A scan always sends the text. If the marked message is not stored, rule 2 was broken and the same page would fail forever, so the folder is scanned again.

`Part`, `Full` and `Delta` map one to one to the store's `More`, `Complete` and `Delta`. Resetting is the daemon's job.

`listen` waits between two looks until the server says that a folder changed, or until `stop` ends ([ADR-0027](../decisions/ADR-0027-new-mail.md), [design](new-mail.md)). Its answer is only a hint to look there. Unlike the other calls it has no time limit from outside, so an adapter bounds every step but the waiting. An adapter that cannot do it leaves it out and is asked every 30 seconds as before.

`Compare` is a delta that only a [comparison](uid-comparison.md) can complete. The daemon commits it and asks again with the next stored messages after the ID that the adapter named, in the order of their bytes. An empty list means that there are no more.

Rules, each with the reason it exists:

1. **Committed before continued.** The daemon asks for the next page only after committing the last one, always from the committed position.
2. **A cursor never promises more than was returned.** Replaying from it must report everything not yet returned. IMAP has no checkpoint inside a QRESYNC or CONDSTORE report, so a report longer than one page repeats the *old* cursor until its last page (D9, D27). An interrupted report starts over and converges.
3. **A scan's cursor dates from its start.** The first delta after `Full` then reports what changed during the scan.
4. **`more: false` means current as of the report,** not as of now. A split report can be older than its last page.
5. **Reconnect after any error, `Expired`, dropped call or failed commit.** The old connection can hold the rest of a report for a position that no longer applies. The daemon calls `disconnect`, and the adapter then forgets the connection and everything read ahead on it.
6. **Page cap:** 125 changes or 1 MiB (ADR-0005). Sender and subject come on top, with at most 1 KiB each, so the adapter shortens them. The daemon checks both and refuses the page.
7. **JMAP: page a scan by anchor, not by position.** A deletion elsewhere shifts positions and hides a message that no later change will mention. If the anchor itself is gone, the scan is `Expired`.
8. **JMAP: `notFound` for an ID from this page is a deletion.** This replaces D15's rule to reject the page. RFC 8620 §5.2 allows an ID to be created in one page and destroyed in a later one, so rejecting would replay the same page forever. It holds only after the reply's account has been checked.
9. **IDs carry the protocol epoch,** such as `UIDVALIDITY/UID`. An old intent can then never hit a new message.
10. **Full UID comparison** is needed for IMAP servers without QRESYNC, because they do not report deletions. An `EXPUNGE` that cannot be mapped to a UID voids the scan (D11).
11. **A comparison always ends.** The ID after which it continues has to grow, or the daemon stops with a protocol error. It deletes nothing before the server's list is complete, and starts over if it is interrupted.
12. **No message is left out.** One that the server names but the adapter cannot read is stored with a placeholder as its text ([why](rejected-answers.md)).
13. **A scan can be left between two pages.** The daemon may ask for anything else in between, also in another folder, and later goes on from the stored position ([why](folder-turns.md)). An adapter must not need a new login for that. Nothing else is interrupted, because a report of changes has no position inside.

## Writes

```rust
enum Written {
    Done,                 // the server confirmed this exact change
    NotSent(Failure),     // nothing left this process
    Refused(Refusal),     // the server answered no: conflict, forbidden, gone, invalid
    Unknown,              // anything else, including a dropped future
}
```

- `write` has no `Result`. A plain error would not say whether the change may have happened, and that is the only question that matters here.
- The intent is claimed durably before the call (D23). `Unknown` is never sent again automatically. The daemon calls `observe` and compares the result with the exact revision it sent (D20), within the read budget of D21 to D24.
- One change per call. Batches (D19) can come later without changing the outcomes.
- After a full scan publishes and its catch-up reads finish, the same folder visit rechecks the queue. If a write finds the position expired again, the daemon resets it and backs off before another attempt.
- `relocate` and `relocated` are the same pair for a move to the archive or the trash ([ADR-0020](../decisions/ADR-0020-moving-mail.md)). `relocate` is never `Done` without a sign that this message moved. It may make a missing archive first, and an error there is `NotSent`, because the move itself did not leave. Deleting for good is a move to nowhere. The adapter checks again that the message is in the trash ([ADR-0021](../decisions/ADR-0021-deleting-for-good.md)).
- An `observe` result never moves a sync cursor.
- `bodies` gives the beginning of some messages, raw from IMAP and in parts from JMAP ([ADR-0022](../decisions/ADR-0022-message-text.md)). It marks nothing as read. A message that is left out counts as one without a readable text, so an adapter returns an error if the answer as a whole was lost.
- `files` names all attachments of a message, and `piece` gets a part of one, at most 1000 KiB ([ADR-0023](../decisions/ADR-0023-saving-attachments.md), [how](saving-attachments.md#built)). Where the next piece begins comes with each piece, so an adapter keeps nothing that a broken connection could lose. `None` means that it is not on the server any more.

## Failures

|Failure|Daemon's reaction|
|---|---|
|`Interrupted`|Reconnect and retry with backoff|
|`Untrusted`|The certificate is not valid for the server, so nothing was sent. Like `Interrupted`, but status says `untrusted-certificate`|
|`Paused(Option<Duration>)`|Hold back the login's sync, writes, checks and submissions for that long, saved across restarts (D25, D26). `None` is a delay that cannot be read and counts as 15 minutes. No pause is longer than 24 hours ([ADR-0011](../decisions/ADR-0011-connections.md))|
|`Expired`|Reset the scope and scan again. Expired at `Start`, or twice in one round, is an error, so it cannot loop|
|`LoginRefused`|Stop the account until the user acts, as SMTP does today|
|`AccessLost`|Skip this folder until the next poll, keep its messages and intents, and tell the user|
|`Protocol`|Commit nothing, retry with backoff, and show it if it persists|

Every failure is shown per account, without server text, because that can contain addresses.

## Submission (F step 4)

The [loopback transport](../../crates/daemon/src/mailbox/jmap/submission.rs) uses the daemon's existing recipient ledger ([T29](../logs/index.md)).

- `open` can prepare a draft but cannot deliver. It returns the prepared request and a 250 for each claimed recipient.
- `content` sends EmailSubmission/set once after the writer acknowledges `sending`. The primary creation receipt determines delivery even if the implicit Email/set fails.
- A lost receipt permits a bounded [evidence check](submission.md#step-4--loopback-jmap-submission) inside the held attempt. Only a positive match can turn uncertainty into acceptance. SMTP has no equivalent.

For a shared login, [the account task](../../crates/daemon/src/mailbox.rs) honors the saved server pause before claiming a submission. It can attempt one message before each sync round, and one between two pages of a scan. A pause from submission also stops sync. An independent SMTP login keeps its own task.

## Accounts

One Aether account is one login and one remote account. Shared JMAP accounts wait until someone needs them. The pause is then simply per account, and D25's result for shared accounts stays on record.

## What storage provides

Schema v5 ([store](../../crates/storage/src/sync.rs), [T26](../logs/index.md)):

1. **`release`** puts a claimed intent back for `NotSent`. After a reset it becomes blocked instead of pending until the new scan is published ([ADR-0019](../decisions/ADR-0019-changing-flags.md)). It is refused once the intent has been checked, since only a write that may have left is checked.
2. **`bind`** gives a remote folder its scope number, the same one every time. `bound` lists them.
3. **`set_pause` and `pause`** hold the wait and when it ends on the wall clock (since schema v7). What is left is never more than the wait. The caller compares overlapping pauses, because only it knows how much time has passed.
4. **`save_check`** keeps the spent reads and the wait on the intent itself. One change per call means one intent per check, so D24's list of IDs is not needed. Claiming starts the record at zero in the same write, as D23 requires. Reads cannot go down.
5. **Marks** are columns of `message`, and the text is in `message_text`. A change of marks writes neither the text nor the search index. In a full scan, a message with changed marks still gets a new row with its text.

6. **`refuse`** ends a claimed intent whose outcome is a certain no, with the reason (schema v6). It no longer holds up the queue and is listed by `refused` until the user dismisses it.

## JMAP over loopback

[D28](../research/protocol-trials.md#d28--jmap-in-the-daemon-tests) implemented the [Mailbox adapter](../../crates/daemon/src/mailbox/jmap.rs), at first in daemon tests. Since step 4 of the [connection design](connections.md#jmap-discovery-and-login) it connects with TLS, logs in with a password or a token and takes the primary mail account from discovery, also in the tests. [D33](../research/protocol-trials.md#d33--the-jmap-adapter-against-stalwart) tried it against Stalwart. The account needs the Mail capability. The single scope is the account's Email collection. IDs are stored as `accountId/emailId` and membership lives in `Marks`, so a move is one update.

The first empty Email/get captures the Email state. Email/query sorts by receivedAt and continues from `anchor:state`. Only a complete scan publishes the state. A short page respects a server-clamped limit. Email/changes requests at most the smaller of the driver limit and maxObjectsInGet. Each call has a single method. A change in session state discards the uncommitted read page and allows one replay from its original position under fresh limits. A changed session never triggers a write replay.

New messages index the subject and preview. Sender, subject, preview and time are only for showing. If one of them is missing or wrong, it stays empty, because Stalwart sends no preview for a message without a text and that kept a whole account from syncing until [T54](../logs/index.md). IDs, mailboxes and flags stay strict. Updates fetch only marks. A write patches one lowercase keyword, clearing with null. A lost or ambiguous reply leaves the claim uncertain for a separate observation. The driver owns cancellation, durability, backoff and the saved server pause.

Each JSON response is capped at 4 MiB before decoding. A page that repeats the anchor or claims changes without advancing its state fails. After 256 pages in one round the adapter reports an interruption, so even an alternating cursor cannot keep the driver busy forever. A large legitimate sync also pays this backoff and continues from the committed position. Test-only limits need measurement before live use.

## IMAP over loopback

[D30](../research/protocol-trials.md#d30--imap-in-the-daemon-tests) implemented the [Mailbox adapter](../../crates/daemon/src/mailbox/imap.rs), at first in daemon tests. Since step 3 of the [connection design](connections.md#imap-login) it connects with TLS and logs in with a password, also in the tests. [D32](../research/protocol-trials.md#d32--the-imap-adapter-against-dovecot) tried it against Dovecot. Each folder that can be opened is a scope, named as the server writes it.

Scan tokens and cursors are the same string: `UIDVALIDITY modseq next count compared`. Every UID below `next` was returned. New messages are fetched as one `UID FETCH next:end` that is read page by page, so a page holds at most its own messages in memory. A scan does the same for one part of 1,000 messages after the other. When it opens the folder, it asks for the UID of every 1,000th message (`FETCH 1000,2000,… UID`), so gaps between UIDs do not matter. Without an answer to that, the rest is one part. Before any other command the adapter reads what is left of the running part and drops it. A scan keeps the modseq from its start (rule 3). A new message moves `next`, so a lost connection repeats at most one page of text.

- **With QRESYNC,** SELECT reports flags and deletions. A report over one page keeps the old cursor until its last page (rule 2). It is held in memory and ends after at most 10,000 changes. A longer one expires the cursor. After the report only `next` moves, up to the UIDNEXT of that SELECT, so a round always ends.
- **Without QRESYNC,** `count` is how many messages are below `next`, and `compared` dates the last [comparison](uid-comparison.md) or the initial CONDSTORE scan. New messages are a delta. A difference in the count triggers a comparison in the same poll, even when flags changed too.
- **With CONDSTORE alone,** `CHANGEDSINCE` reports changed flags. A comparison covers missing or decreasing modification sequence numbers, a report over 10,000 changes and the daily check ([D36](../research/protocol-trials.md#d36--dovecot-without-qresync)).
- **With neither extension,** the folder is also compared after Aether changed a flag and every 10 minutes.

Sender and subject are asked for as header lines and not as ENVELOPE, together with the time the server received the message. The adapter [steps over](rejected-answers.md) a FETCH answer that the library rejects if its UID is certain, and over an odd `* FLAGS`. Any other rejected answer stops the folder.

Rule 10 says that an EXPUNGE without a UID voids the scan. This adapter uses the sequence position only to adjust the expected count. The next report or comparison identifies the deletion. The scan is still published, and the deletion follows.

A write counts as done only if the answer shows the flag on that UID, because OK alone also comes for a message that is gone. A NO without a specific code stays unknown. A UID from another epoch is never sent.

The driver changed with it. `NotSent(Expired)` resets the folder, which holds its queue until it is scanned again. `Protocol`, from a write or a page, no longer keeps the same folder's new mail or the other folders waiting. The round still ends with that error and backs off.

Known limits, to settle before live accounts:

- Without either extension, a flag changed elsewhere can take 10 minutes to show. A server that silently omits a flag from a CONDSTORE report may leave it stale until the daily comparison.
- The text comes after the list, one folder after the other ([how](message-text.md#fetching-in-detail)).
- Sender and subject share 8 KiB. A message with many hundreds of senders is listed without its subject if that comes later.
- A placeholder stays until the folder is scanned again.
- A rejected answer still stops its folder if it is not a FETCH or if its UID is not certain.
- Text must arrive in UID order, which servers do but the RFC does not promise. Any other order is a protocol error.

## Order of work

1. Storage, schema v5 to v7: done.
2. The trait in the daemon: done.
3. JMAP sync and submission against loopback scripts are done ([T28 and T29](../logs/index.md)).
4. The IMAP adapter against loopback scripts is done ([T30](../logs/index.md)).
5. Both connect to the servers of stored accounts ([T35](../logs/index.md)), only with `aetherd serve --sync`.

Live accounts remain backlog I.

## Still open

Before live accounts: the rest of the [connection design](connections.md#order-of-work).

Known limits of the sync task:

- Between two folders and between two pages of a scan, the task does [what the user waits for](folder-turns.md) first. A report of changes and a comparison still run to their end.
- A server that says nothing while it owes an answer, or a network that went away during a call, holds the account for up to 60 seconds (`ANSWER_LIMIT`, since [T74](../logs/index.md#t74--a-limit-on-silence-in-a-call)). The account shows `synced` until then. A whole call still has 5 minutes. A server that needs more than 60 seconds before the first byte of an answer would be asked the same again and again.
- Uploads keep the 5 minutes: the copy in Sent over IMAP, and the message and its submission over JMAP. SMTP has [limits of its own](submission.md).
- Serializing JMAP sends and sync honors login-wide pauses. During a scan one message is sent between two pages.
