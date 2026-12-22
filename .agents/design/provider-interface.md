# Adapter contract (backlog C) • proposed • 2026-12-22

Not approved yet. It replaces the short proposal that stood here. Evidence: protocol trials [D9 to D27](../research/protocol-trials.md), [provider study](../research/providers.md) and the [storage behaviour](sync-engine.md#storage-behavior--2026-12-22). It covers mail over JMAP and IMAP. Gmail and Graph are expected to fit but are untested. Calendars get their own contract in backlog K.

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

```rust
enum Position<'a> { Start, Resume(&'a str), Since(&'a str) }

enum Coverage {
    Part(String),                          // more of a full scan follows
    Full(String),                          // end of a full scan
    Delta { cursor: String, more: bool },
}

struct Batch { coverage: Coverage, changes: Vec<Change> }

trait Mailbox: Send + 'static {
    async fn scopes(&mut self) -> Result<Vec<RemoteScope>, Failure>;
    async fn page(&mut self, scope: &RemoteScope, from: Position<'_>, limit: usize)
        -> Result<Batch, Failure>;
    async fn content(&mut self, scope: &RemoteScope, id: &str, limit: u64, sink: &mut Sink)
        -> Result<(), Failure>;
    async fn write(&mut self, scope: &RemoteScope, change: &Mutation) -> Written;
    async fn observe(&mut self, scope: &RemoteScope, id: &str) -> Result<Observed, Failure>;
}
```

`Part`, `Full` and `Delta` map one to one to the store's `More`, `Complete` and `Delta`. Resetting is the daemon's job.

Rules, each with the reason it exists:

1. **Committed before continued.** The daemon asks for the next page only after committing the last one, always from the committed position.
2. **A cursor never promises more than was returned.** Replaying from it must report everything not yet returned. IMAP has no checkpoint inside a QRESYNC report, so a report longer than one page repeats the *old* cursor until its last page (D9, D27). An interrupted report starts over and converges.
3. **A scan's cursor dates from its start.** The first delta after `Full` then reports what changed during the scan.
4. **`more: false` means current as of the report,** not as of now. A split report can be older than its last page.
5. **Reconnect after any error, `Expired`, dropped call or failed commit.** The old connection can hold the rest of a report for a position that no longer applies. The daemon enforces this by dropping the adapter's connection, so no adapter has to remember it.
6. **Page cap:** 125 changes or 1 MiB (ADR-0005). The daemon checks it and refuses the page.
7. **JMAP: page a scan by anchor, not by position.** A deletion elsewhere shifts positions and hides a message that no later change will mention. If the anchor itself is gone, the scan is `Expired`.
8. **JMAP: `notFound` for an ID from this page is a deletion.** This replaces D15's rule to reject the page. RFC 8620 §5.2 allows an ID to be created in one page and destroyed in a later one, so rejecting would replay the same page forever. It holds only after the reply's account has been checked.
9. **IDs carry the protocol epoch,** such as `UIDVALIDITY/UID`. An old intent can then never hit a new message.
10. **Full UID comparison** is needed for IMAP servers without QRESYNC, because they do not report deletions. An `EXPUNGE` that cannot be mapped to a UID voids the scan (D11).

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
- An `observe` result never moves a sync cursor.

## Failures

|Failure|Daemon's reaction|
|---|---|
|`Interrupted`|Reconnect and retry with backoff|
|`Paused(Option<Duration>)`|Hold back the login's sync, writes, checks and submissions for that long, saved across restarts (D25, D26). `None` is a delay that cannot be read. How such a pause ends is undecided|
|`Expired`|Reset the scope and scan again. Expired at `Start` is an error, so it cannot loop|
|`LoginRefused`|Stop the account until the user acts, as SMTP does today|
|`AccessLost`|Stop this scope, keep its messages and intents, and tell the user|
|`Protocol`|Commit nothing, retry with backoff, and show it if it persists|
|`Unsupported`|Keep the intent and show that the server cannot do it|

Every failure is shown per account, without server text, because that can contain addresses.

## Submission (F step 4)

JMAP submission fits the daemon's existing `Transport` with three changes:

- `open` uploads the message and creates the draft, then reports 250 for each recipient. Its rule changes from "must not send content" to "must do nothing that can deliver".
- `content` sends EmailSubmission/set and turns the answer into the reply codes the ledger already knows, as the SMTP transport does for its own refusals.
- One new step, `evidence`, runs after an unknown outcome and may only turn it into accepted ([submission](submission.md#jmap-lifecycle)). SMTP has none.

A paused login must wait *before* claiming a submission. Otherwise each pause uses up one of its 8 attempts.

## Accounts

One Aether account is one login and one remote account. Shared JMAP accounts wait until someone needs them. The pause is then simply per account, and D25's result for shared accounts stays on record.

## What storage lacks

Found by checking the contract against the current [store](../../crates/storage/src/sync.rs). Schema v5 would add:

1. **Release.** A claimed intent can only become done. A write refused before it left (`NotSent`) would stay uncertain forever, although D25 requires it to be ready again. Shown by a test in D27.
2. **Scope binding.** Nothing maps a scope number to its remote folder.
3. **Pause.** Nowhere to save the remaining wait.
4. **Flag check progress.** The record from D22 to D24 has no home.
5. **Message state apart from text.** A message is one string, so marking it read rewrites and reindexes the whole body. Flags and mailboxes need their own columns.

Attachments and message bodies on demand need their own design before `content` is built.

## Order of work

1. Schema v5 with items 1 to 4, and item 5 for flags and mailboxes.
2. The trait in the daemon in place of `Provider`, with the D27 models as its tests. Still synthetic.
3. The JMAP adapter against the loopback scripts, then F step 4.
4. The IMAP adapter. It needs a decision on imap-next (D7).

Live accounts remain backlog I.

## Decisions needed

1. Approve this contract, including rule 8, which reverses part of D15.
2. Approve schema v5 as listed. Existing profiles are synthetic, so v4 would be refused as v3 was.
3. Approve one login per account for now.
4. Later, before live accounts: how a pause ends when its delay is unreadable or far too long.
