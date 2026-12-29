# Preliminary relational model • proposal

[Evidence](../research/synchronization.md). Prefix every primary, unique and foreign key below with account_id. Enable foreign keys on every connection. Surrogate local IDs survive temporary lack of a remote ID.

|Relation|Identity and constraints|
|---|---|
|account|id, provider, secret, status, generation (implemented: id, address, secret and its kind, and one `server` per protocol, [ADR-0011](../decisions/ADR-0011-connections.md))|
|scope|scope_id, kind, remote folder or query definition, epoch, committed cursor, pending page, scan generation|
|message|local_id, provider ID when stable, envelope, date, raw blob reference, body availability, remote version|
|membership|scope_id, epoch, remote key unique, local_id, flags, modseq, last seen scan. IMAP key is UID. Labels allow many memberships|
|thread_edge|child, parent candidate, evidence. Index Message-ID without uniqueness|
|draft_revision|draft_id, revision, base, body, attachment refs. Immutable until retention permits pruning|
|intent|operation UUID, target, base version, payload revision, dependency, state, next attempt, lease, safe error class|
|submission|operation, recipient, attempt, immutable MIME reference, envelope, phase, outcome|
|blob|opaque ID, size, integrity digest, temporary or complete, references|
|event|calendar, href or provider key, ETag, raw resource, UID, recurrence overrides, local base|
|change|monotonic local revision, affected keys, tombstones|

Index membership by message, inbox by received time and stable tie-breaker, queue by state and due time. Map FTS rowids to account-filtered messages and recheck account before snippets. Persist content and search updates transactionally or expose explicit incomplete indexing. Keep pending operations outside rebuild generations. Write and sync files before committing references, sweep unreferenced complete files after recovery. Test migrations on copies with integrity checks and rollback plan.

[ADR-0002](../decisions/ADR-0002-encryption.md) requires application-managed encryption across the database, sidecars, full-text index and referenced files. The logical schema above makes no encryption guarantees. Validate the chosen storage engine and key lifecycle before persisting private data.

See [encrypted storage proposal](encrypted-storage.md) for a proposed chunk representation, lock behavior and backup boundary.

## Schema v1 • 2026-12-22

[Actual schema](../../crates/storage/src/schema.sql) takes precedence over the proposed relation list for current behavior. Scope stores unsigned identifiers and revision as eight-byte big-endian BLOBs, committed cursor and optional full-scan continuation. Messages have scoped remote IDs and `born`/`seen` generations, and each scope stores its `visible` and staging `generation` (schema v2). Schema v3 adds the outbox: `submission`, `submission_chunk` and `submission_recipient` ([outgoing mail](submission.md)). FTS5 uses message as external content and transactional insert/delete triggers. Schema v5 moves the text to `message_text`, which the index now reads, and adds flags and mailboxes to `message`, a remote folder to `scope`, check progress to `intent`, and `pause` ([contract](provider-interface.md#what-storage-provides)). Schema v6 adds refused intents. Schema v7 moves servers out of `account` and gives a pause its end. Only rows of the visible generation appear in scoped search. Schema v8 adds sender, subject and time received to `message`, a `mailbox` table with names and roles, and `placed`, which lists the messages of each mailbox by time and is written only by triggers ([reading mail](reading-mail.md)). The tables that a server can fill again are in [mail.sql](../../crates/storage/src/mail.sql). Schema v9 adds `content` for fetched texts, named by the ID of a message instead of its row, with `content_html` and `attachment` beside it and a search index of its own ([message text](message-text.md#5-the-profile)). `fetched` in `message` says whether its text is there. No draft tables yet, and attachments are only listed.

Intent IDs are 16 caller-provided bytes unique per account. Resolve marks a row done for deduplication. Completed payloads remain encrypted and retained pending a retention design. v6 to v10 profiles are [migrated](encrypted-storage.md#migration). All other versions are refused.

Schema v10 adds drafts and what a reply needs ([writing mail](writing-mail.md)). Schema v11 adds `calendar` and `event` ([calendar.sql](../../crates/storage/src/calendar.sql), [design](calendar.md#step-2--calendars-from-a-link--2026-12-30)) and touches nothing else. A calendar has a name, its secret link, the time zones that it describes itself and when it was last here. An event has its UID and the bytes that the server sent, with all of its changed dates. `mark` tells whether anything changed that matters, and `ends` is a moment after which it has no date any more, or NULL. Both can be calculated again from the bytes. Dates are never stored. For CalDAV an event will need its address and version (ETag), which a link does not have.
