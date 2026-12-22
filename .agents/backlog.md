# Work queue • see [approved scope](decisions/ADR-0001-sync-core.md)

All application work requires explicit implementation approval. IDs refer to prerequisites, not dates.

|ID|Depends on|Acceptance|
|---|---|---|
|A review ✓|research report|record approved scope, open questions and rejected choices|
|B environment ✓|A, dependency approval|locked Nix builds repeat and audit passes|
|C protocol evaluation|B|[Synthetic replay fixtures](testing/sync-scenarios.md) complete. [Candidate probes](research/protocol-trials.md) cover selected APIs. The [adapter contract](design/provider-interface.md) is approved ([ADR-0009](decisions/ADR-0009-adapter-contract.md)). Its storage (T26) and the daemon's sync task (T27) are done. Next: the JMAP adapter. Library adoption remains open.|
|D storage|B, [ADR-0003](decisions/ADR-0003-storage.md)|Schema v1, encrypted recovery, crash tests and scoped search implemented. Older schemas unsupported. Future migrations need explicit tests.|
|E service|C,D, [ADR-0004](decisions/ADR-0004-synthetic-daemon.md)|Synthetic daemon and lock controls implemented. Real adapters, GUI and session lifecycle remain open. [ADR-0005](decisions/ADR-0005-lock-and-cancellation.md) lock path and cancellation implemented. [W9](findings/daemon-review.md) inventory replacement fixed in schema v2 ([T17](logs/index.md)).|
|F submission|D, SMTP review|partial recipients and unknown outcome never duplicate automatically. [ADR-0007](decisions/ADR-0007-outgoing-mail.md) approved. Steps 1 (outbox storage, T19), 2 (daemon, T21) and 3 (SMTP transport, T23) are done. Step 4 (JMAP) remains and waits for the backlog C adapter contract.|
|G UI comparison|B|equivalent keyboard, accessibility and hardware measurements|
|H provider onboarding|A, registration owner|document consent and release eligibility per account. Password accounts are done ([ADR-0008](decisions/ADR-0008-account-passwords.md), T24). OAuth accounts wait for the registration owner.|
|I live adapters|E,F,H, synthetic contracts|opt-in test accounts pass matrix|
|J inbox and compose|E,F,G, rendering review|R1/R5 with editor crash recovery|
|K calendar|D,H|R3 including recurrence conflicts and scheduling|
|L booking isolation|K, guarantee decision|race tests pass without mail service dependency, deployment separately approved|
|M release review|relevant feature tasks|security, resource, reproducibility and regression evidence|
