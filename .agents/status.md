# 2026-12-22 • lock is fast, inventory replacement is fast, the outbox runs in the daemon

[ADR-0005](decisions/ADR-0005-lock-and-cancellation.md) is complete and verified in [T12 and T13](logs/index.md). W1–6 are fixed. No host service, live mail, GUI or automatic lock, and the daemon has no accounts, so it sends nothing.

[W9](design/inventory-replacement.md) is fixed in schema v2 ([T17](logs/index.md)): replacing 10,000 indexed messages takes 1.9 ms instead of 28.6 s, and cleanup runs in lock-interruptible turns. v1 profiles are refused. Core dumps are off ([T15](logs/index.md)). The outgoing mail queue ([ADR-0007](decisions/ADR-0007-outgoing-mail.md)) has its storage in schema v3 ([T19](logs/index.md)) and its daemon task, tested against loopback SMTP ([T21](logs/index.md)). The SMTP transport over TLS is implemented and tested the same way ([T23](logs/index.md)). JMAP submission waits for backlog C.
