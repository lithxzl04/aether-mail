# 2026-12-22 • lock path and cancellation implemented

[ADR-0005](decisions/ADR-0005-lock-and-cancellation.md) is implemented in crates/daemon and verified in [T12](logs/index.md). W1 and W3–6 are fixed. [W2](findings/daemon-review.md) is partly fixed: a long storage transaction can still delay a lock past 2 s, which blocks live adapters. No host service, live mail, GUI, automatic lock, submissions or commits.
