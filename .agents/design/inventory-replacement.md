# W9 inventory replacement • implemented • 2026-12-22

Implemented as schema v2 in [T17](#t17-implementation). The proposal below was written against the writer at 40fe46e with T13 working tree changes. [W9](../findings/daemon-review.md) is fixed.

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

## T16 cleanup batches • 2026-12-22

[ADR-0006](../decisions/ADR-0006-lock-follow-ups.md) made a 0.5 s limit per cleanup batch a condition for implementation. T14 broke it, so T16 asked whether smaller batches fix that and what causes the slow batches. Same probe and host as T14: 5,000 skewed messages, full ID turnover, external content, release build. One run per setting, plus one repeat of the default. The host was not quiet: a browser started during the last four runs and 3.6 GB of swap was in use. No compiler ran, checked every 5 s. Absolute times differ from T14 by up to 2×, so compare patterns, not single values. Times in ms. 25-row batches give 201 batches, 10-row batches give 501.

|Cleanup setting|Rows reused|Total|p50|p95|Max (at batch)|Over 500 ms|Final checkpoint|
|---|---|---:|---:|---:|---:|---:|---:|
|25 rows, two runs|no|23756 / 17711|41 / 34|347 / 253|1221 (150) / 871 (117)|4 / 1|15 / 8|
|25 rows, two runs|yes|21506 / 24294|37 / 54|300 / 341|691 (161) / 931 (157)|3 / 5|26 / 17|
|10 rows|no|16947|12|135|666 (447)|2|57|
|10 rows|yes|22981|17|164|1428 (447)|5|50|
|25, WAL autocheckpoint off|no|14314|30|171|603 (31)|1|698|
|25, WAL autocheckpoint off|yes|15110|31|206|440 (135)|0|565|
|25, FTS5 automerge off|no|12344|28|186|1797 (191)|3|26|
|25, FTS5 automerge off|yes|9386|24|163|1652 (191)|1|23|
|25, both off|no|7489|23|163|1305 (191)|1|331|
|25, both off|yes|8950|23|164|1302 (191)|1|342|

Observed:
- Smaller batches cut p50 and p95 roughly in proportion, but not the maximum: 666–1428 ms with 10 rows against 691–1221 ms with 25. The number of rows does not bound the slowest batch.
- Slow batches are rare: 0–5 per cleanup are over 500 ms.
- With FTS5 automerge off, the slowest batch fell at the same position in all four runs (191 of 201) and took 1.3–1.8 s, while cleanup totals fell by up to two thirds. An inference, not checked against the FTS5 segment structure: one forced crisis merge (FTS5 forces one when a level reaches 16 segments by default) replaces many small automerges.
- With WAL autocheckpoint off, the slowest batch fell to 440–603 ms, but the checkpoint afterwards took 565–698 ms in one step. The checkpoint work moves, it does not disappear.

Interpretation: the batches that break 0.5 s pay for index merges and WAL checkpoints. Those fire at thresholds, independent of how many rows a batch deletes. Bounding every step would mean running them as their own small steps: FTS5 `merge` with a small page budget and a PASSIVE checkpoint between batches. That is not measured. Whether a lock interrupt stops an FTS5 merge promptly was not tested either. T13 interrupted a transaction full of FTS deletes, but did not aim at a merge. Even the worst step here (1.8 s) is far below the 12–34 s of replacing the inventory in one transaction.

## T17 implementation • 2026-12-22

The user dropped the 0.5 s batch condition after T16 and directed implementation ([ADR-0006](../decisions/ADR-0006-lock-follow-ups.md)). Schema v2 in [schema.sql](../../crates/storage/src/schema.sql) and [sync.rs](../../crates/storage/src/sync.rs):
- Scope has `visible` and `generation`, where generation >= visible. Only Reset raises the generation. Overflow fails with RevisionExhausted.
- `apply` keeps its signature. More and Complete stage with the three per-ID rules above, binding visible and generation as parameters. Complete then sets visible = generation. Delta deletes the visible row of the ID and inserts the new one at the visible generation, bounded by the page cap. Reset blocks pending intents as before and deletes nothing.
- `Store::clean(limit)` deletes up to `limit` rows with seen < visible, across all scopes, in one statement that rereads the scope pointers. The daemon writer runs one 25-row turn whenever its queue is empty and work may remain: after unlock and after each snapshot. A lock interrupts a turn like any other transaction.
- v1 profiles are refused with UnsupportedSchema, by the user's exception to ADR-0003.

Not done from the proposal: protocol epochs are a caller contract, documented on `Change`, not enforced by storage. There is no cap on staging growth or disk-pressure error beyond SQLite's own. Rows of an abandoned scan wait for the next publication (marked `shortcut:` in `clean`). Status latency under contention was not measured.

Tests: a query-plan check that the per-ID statements use the unique index and cleanup uses `dead`. A model test with 100 random histories over three accounts, checking visible rows and `search` after every step and an empty remainder after full cleanup. Each of four deliberate mutations made it fail: the extend guard, the expire step, the drop-future step and the cleanup predicate. An FTS5 `optimize` merge interrupted at 50 ms stopped at 50.4 ms, against 511 ms uninterrupted, and the index stayed consistent. The daemon test locks 5.3 ms into cleaning 1,000 indexed rows, then a later session finishes the cleanup.

