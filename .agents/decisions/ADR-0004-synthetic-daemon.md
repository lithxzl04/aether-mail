# ADR-0004 • Synthetic service and local IPC trial

The threading and serial lock path are superseded by [ADR-0005](ADR-0005-lock-and-cancellation.md).

2026-12-22. The user directed continuation of the proposed daemon, independent account workers, dedicated storage thread, local socket, backoff, explicit vault controls and synthetic integration tests. This authorizes the local trial only. No live accounts, automatic unlock, user-unit installation or host modifications.

Use a foreground service independent of short-lived clients. Keep SQLCipher on one blocking owner thread per unlocked session. Two fixed synthetic accounts each get a thread and interruptible delay. An eight-event synchronous channel applies backpressure. At this scale standard threads avoid another runtime. Reassess when introducing async network transports or larger account counts. The default remains locked.

[IPC trade-offs](../design/ipc.md) favor a private Unix socket for this test. A shared binary provides the controller and daemon. The control path is serialized to order lock and unlock. A slow client can delay later commands. A separate control path or bounded concurrent framing may be needed before general-purpose queries. See [T8](../logs/index.md). Keep this profile separate from all real data.
