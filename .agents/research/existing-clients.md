# Client study • 2026-12-22

[References and observed heads](references.md). High confidence for code/manual observations, medium for project claims. These are lessons to test, not imported implementations. No runtime measurements. Unlisted dimensions of schema, auth, recovery, threading, offline use and shortcuts remain unverified.

- C1 Thunderbird S00 is an experimental mirror. S131 lines 2501–28 rebuilds on changed UIDVALIDITY and otherwise compares sorted IDs. Line 1572 retrieves an offline operation. S132 declares thread tables. Test stale queued actions separately from disposable remote rows.
- C2 Mailspring S01 README describes Electron spawning sync and local mail queries. Process separation alone cannot prove GUI-independent lifetime. Test closing the last window.
- C3 Geary S130 describes conversation UI. S133 registers SQLite FTS5 tokenizer and matches functions and includes upgrade monitoring. Measure multilingual ranking and upgrade time before custom indexing.
- C4 Himalaya S03 documents pimdir with Neverest, multiple transports and external OAuth token commands. Test offline store divergence and credential helper failures without logging output.
- C5 Pimalaya S04/S125 maps io-email to protocol state machines. Evaluate io-email separately from S76 email-lib. Check actual release continuity, extension coverage and ownership of retries.
- C6 Ratatoskr S05 describes Iced, four providers, JWZ threading and compressed content beside SQLite. Explicit production warning limits inference. Test account boundaries and orphaned blobs.
- C7 Chithi S06 reports Tauri/Vue, SQLite, separate keyring, raw JMAP HTTP, Lettre and reply threading. Compare missing-parent behavior and keyring outages.
- C8 aerc S07/S115/S135 separates backend manuals, account settings and contextual bindings. Adopt context tests, exclude secrets from preferences.
- C9 Notmuch S08/S116 supports nested thread searches. Validate thread versus individual hit semantics before defining filters.
- C10 isync S09/S134 propagates changes both ways and stores synchronization state per mailbox pair. Inject a crash between local edits and remote acknowledgment.
- Access gaps S113 returned a browser challenge and S114 a 404. Used S130–133 instead. Recheck exact upstream revisions before relying on moving branches.
