# 2026-12-22 • lock is fast, inventory replacement is not

[ADR-0005](decisions/ADR-0005-lock-and-cancellation.md) is complete and verified in [T12 and T13](logs/index.md). W1–6 are fixed. [W9](findings/daemon-review.md) is new: replacing a large indexed inventory after a rescan takes tens of seconds in one transaction, which blocks live adapters. No host service, live mail, GUI, automatic lock, submissions or commits.

[W9 inventory replacement proposal](design/inventory-replacement.md) measured in T14. It fails one [ADR-0006](decisions/ADR-0006-lock-follow-ups.md) condition (a 755 ms cleanup batch), and [T16](logs/index.md) shows smaller batches do not fix it, so schema v1 stays. Core dumps are off ([T15](logs/index.md)).
