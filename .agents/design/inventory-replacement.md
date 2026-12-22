# W9 inventory replacement • proposal • 2026-12-22

[Current writer](../../crates/storage/src/sync.rs) at 40fe46e with T13 working tree changes. [W9](../findings/daemon-review.md) remains open. No implementation or schema change approved.

Keep unchanged rows, publish the new generation atomically and reclaim obsolete rows between foreground requests. Reuse saves indexing work on small changes. A pointer swap also handles complete ID turnover, where reuse alone left a 33 s publish in the earlier 10,000-message trial.

## Proposed writer contract

- Key every lookup by account and scope. Include the protocol epoch in message identity so reused IDs after UIDVALIDITY changes cannot inherit old state. Keep a durable high-water mark per scope. Allocate a strictly increasing generation G on first scan or reset, fail on overflow and never recycle abandoned numbers.
- Read only rows with `born <= visible AND visible <= seen`, including FTS joins before ordering and limiting. During a scan visible stays at V. For each put, remove future versions of that ID with different content, then clamp different versions with seen > V to V. Extend an equal version to G only if seen >= V, otherwise insert with born = seen = G. A delete does the first two steps with no version spared. These rules prevent abandoned edits from leaking and expired rows from reappearing early. The probe compares only bodies. Compare all stored content before reuse.
- Commit each page with its checked revision and continuation. Complete includes the final page, cursor, epoch and visible = G in one transaction. Missing IDs expire automatically. Reset invalidates progress and abandons staging without bulk deletion. Preserve the existing transition of pending intents to blocked on reset. Never purge or retarget intents during publication or cleanup.
- Delta requires a current cursor and no active scan. Apply changes to visible versions directly with their checkpoint, keeping V fixed. Advancing V on a delta would hide untouched IDs. Reject stale pages using the existing revision check.
- Delete only rows with seen < visible in bounded transactions using the cleanup index and FTS triggers. Recheck the scope pointer inside each transaction. After lock or crash, retry from this predicate on unlock. Earlier commits stand. Abandoned future rows expire only after a later publication. Cap staging growth and pause new scans with an actionable error under disk pressure. Repeated resets without completion need a separate bounded sweep of abandoned future rows before deployment.
- Start testing with 25 deletions per turn. Check lock and serve queued status and account work between turns. Measure end-to-end status tails under contention against the 15 s controller timeout. A row count cannot guarantee a time bound. Keep rebuild_search as explicit interruptible maintenance over all retained rows, including staged rows that might become visible. Verify search after rollback, rebuild and cleanup.

## T14 evidence

[Probe and reproduction](../../experiments/storage/README.md#w9-inventory-replacement), pinned SQLCipher 4.21.0, i5-4300U, WAL and synchronous FULL. One synthetic scope, 5,000 skewed messages up to 8 KiB, release build, external-content FTS5. One trial per combination, 125 rows per scan page and 25 per cleanup batch. Search is the median of 11 warm queries for `w1 OR w2`. File size excludes WAL and is measured at the end. Times in ms.

On an empty copy of the probe schema, EXPLAIN QUERY PLAN for both per-ID updates used dead(scope, seen). Unary + on seen excluded that range condition from index selection. Both plans then used the unique index on scope and remote_id. Both comparison operands are integers here. Recheck affinity and plans on any schema or engine change. Earlier reuse scans of 744–1002 s on this workload and 421–602 s on 10,000 uniform messages used the poor plan. The older fast variant without the visibility guard failed the model.

|Changes|Strategy|Scan total / max page|Publish|Cleanup total / max batch|Search before / after|MiB|
|---|---|---:|---:|---:|---:|---:|
|1%|Reindex, inline|12448 / 828|12370|—|175.7 / 170.8|134|
|1%|Reuse, inline|1860 / 107|64|—|172.0 / 172.9|68|
|1%|Reindex, batches|12532 / 720|2|14705 / 251|260.7 / 171.1|134|
|1%|Reuse, batches|1895 / 104|3|70 / 45|175.8 / 175.2|68|
|All IDs|Reindex, inline|12513 / 694|12761|—|171.4 / 170.7|134|
|All IDs|Reuse, inline|12639 / 685|10936|—|183.4 / 173.5|134|
|All IDs|Reindex, batches|12078 / 672|1|14469 / 253|254.7 / 171.2|134|
|All IDs|Reuse, batches|12675 / 723|2|16606 / 755|256.7 / 179.8|134|

The combined approach published in 2–3 ms. With full turnover it spent 16.6 s cleaning and one batch took 755 ms. Test smaller batches too. Search slowed while obsolete postings remained. Budget space for both inventories, indexes and WAL. Deleting rows allows page reuse without guaranteeing file shrinkage or secure erasure. Review retention before real mail.

Earlier handoff measurements with 10,000 uniform messages and 125-row cleanup batches gave 33.4–34.4 s inline, 1–4 ms pointer publication, 35–38 s full cleanup, longest batch 1.1–1.5 s, search about 60 ms before and 45 ms after. Reuse with 1% changes used 147 versus 288 MiB. Earlier 5,000 skewed trials saw 12.9–14 s inline and 17–20 s full cleanup with 25-row batches peaking at 250–490 ms. Earlier small-change cleanup took 0.2–0.3 s. Contentless deletion took 2–3 times longer in an earlier trial with batches up to 4.3 s. Keep external content. Prior timings varied up to 1.9×. Only the 5,000 external case was repeated with corrected plans.

Confidence is high for the observed plan and single-scope model, limited for service latency. The probe separates final staging from publication. A real Complete also pays for its last page. Before adoption test account and epoch isolation, duplicate pages, deltas, repeated resets, intent preservation, disk exhaustion, interrupted cleanup, crash recovery and FTS rebuild in the actual writer. Follow [ADR-0003](../decisions/ADR-0003-storage.md) for backup, migration and restore or seek explicit approval for a disposable-profile exception.
