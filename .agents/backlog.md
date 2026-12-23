# Work queue • see [approved scope](decisions/ADR-0001-sync-core.md)

All application work requires explicit implementation approval. IDs refer to prerequisites, not dates.

|ID|Depends on|Acceptance|
|---|---|---|
|A review ✓|research report|record approved scope, open questions and rejected choices|
|B environment ✓|A, dependency approval|locked Nix builds repeat and audit passes|
|C protocol evaluation|B|[Synthetic replay fixtures](testing/sync-scenarios.md) complete. The [adapter contract](design/provider-interface.md) is approved ([ADR-0009](decisions/ADR-0009-adapter-contract.md)). Storage (T26), the daemon's sync task (T27), loopback JMAP (T28 and T29) and [loopback IMAP](design/provider-interface.md#imap-over-loopback) (T30) are done, and both adapters are part of the daemon (T35). [IMAP comparison and CONDSTORE](design/uid-comparison.md) passed local Dovecot trials (T37–38). A message the IMAP parser rejects [no longer stops its folder](design/rejected-answers.md) (T39).|
|D storage|B, [ADR-0003](decisions/ADR-0003-storage.md)|Schema v1, encrypted recovery, crash tests and scoped search implemented. v6 and v7 profiles are migrated to v8 ([ADR-0011](decisions/ADR-0011-connections.md), [ADR-0018](decisions/ADR-0018-reading-mail.md)), older ones are refused.|
|E service|C,D, [ADR-0004](decisions/ADR-0004-synthetic-daemon.md)|Synthetic daemon and lock controls implemented. IMAP and JMAP adapters run with `serve --sync` (T35). It locks with the desktop session (T42). Mail can be read through [mail.sock](design/ipc.md#mailsock) (T43). A first [window](design/user-interface.md#what-is-built) shows the inbox and plain text (T44), and marks mail as read and stars it (T45), archives it and moves it to the trash (T46). It shows the other mailboxes (T47) and deletes mail in the trash for good (T48). Running as a service remains open. [ADR-0005](decisions/ADR-0005-lock-and-cancellation.md) lock path and cancellation implemented. [W9](findings/daemon-review.md) inventory replacement fixed in schema v2 ([T17](logs/index.md)).|
|F submission|D, SMTP review|Partial recipients and unknown outcomes never duplicate automatically. [ADR-0007](decisions/ADR-0007-outgoing-mail.md) approved. Steps 1 (storage, T19), 2 (daemon, T21), 3 (SMTP, T23) and 4 ([loopback JMAP](design/submission.md#step-4--loopback-jmap-submission), T29) are done for synthetic accounts. Live validation remains in I.|
|G UI comparison ✓|B|equivalent keyboard, accessibility and hardware measurements. [Done](research/gui-frameworks.md#g3--the-same-program-in-three-toolkits--2026-12-23), and GTK4 is approved ([ADR-0017](decisions/ADR-0017-user-interface.md))|
|H provider onboarding|A, registration owner|document consent and release eligibility per account. Password accounts are done ([ADR-0008](decisions/ADR-0008-account-passwords.md), T24). Connecting and logging in to IMAP and JMAP is [done](design/connections.md) (T31 to T35). OAuth accounts wait for the registration owner.|
|I live adapters|E,F,H, synthetic contracts|Opt-in test accounts pass the matrix. Everything [before a real account](design/connections.md#still-open-before-a-real-account) is built: rejected messages (T39), the [copy a migration keeps](design/migration-copy.md) (T40), the [recovery code](design/profile-recovery.md) (T41) and [session locking](design/session-lock.md) (T42). Contacting a hosted provider needs the user's approval.|
|J inbox and compose|E,F,G, rendering review|R1/R5 with editor crash recovery|
|K calendar|D,H|R3 including recurrence conflicts and scheduling|
|L booking isolation|K, guarantee decision|race tests pass without mail service dependency, deployment separately approved|
|M release review|relevant feature tasks|security, resource, reproducibility and regression evidence|
