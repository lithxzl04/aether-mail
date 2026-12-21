# Sync evidence • 2026-12-22

Y1 High, [P1–4](protocols.md) and [Gmail sync](https://developers.google.com/workspace/gmail/api/guides/sync), [Graph messages](https://learn.microsoft.com/en-us/graph/delta-query-messages). Gmail history can return 404. Graph tracks changes per folder. IMAP has UID epochs and JMAP has typed state. A single monotonic account offset cannot represent these. Test independent reset and replay per scope.

Y2 High, [S27 §§2,11 and S28 §4.4](references.md). WAL permits readers alongside a single writer. Long reads impede checkpoints. SQLite documents a WAL reset corruption fix in 3.51.3 and backports. External-content FTS requires index consistency management. Verify linked version or documented fix, bound reader lifetime, update search within writes and test rebuild. WAL alone provides no network atomicity.
