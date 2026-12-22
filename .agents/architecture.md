# Architecture • [approved direction and scope](decisions/ADR-0001-sync-core.md)

Recommend a Rust workspace with two processes and three initial build units. A pure core owns typed identities, merge rules, command definitions and scheduling semantics. A service owns account workers, adapters, auth, storage, search, MIME, submission, calendar and notifications. A GUI owns views, theme, key mapping and editor interaction. Keep these as modules until build or ownership evidence warrants more crates. Version IPC contracts explicitly. Share synthetic test support. Optional booking is independent.

GUI → local paged query or durable command → service → SQLite read model and intent log → bounded account workers → remote providers. Change notifications invalidate local views. UI never waits for a remote read. Load cached headers before bodies, render untrusted content outside privileged logic.

## Why this shape
- [Y1–2](research/synchronization.md) favor scoped checkpoints and one write authority. A database per account improves physical isolation but complicates unified paging and migrations. Propose one DB with composite account keys subject to [application-managed encryption](decisions/ADR-0002-encryption.md). A shared writer risks noisy neighbors, enforce fair bounded batches.
- [IPC](design/ipc.md) buys GUI-independent sync at the cost of lifecycle, compatibility and failure handling. A library inside GUI alone misses background use. Avoid a process per account until faults justify isolation.
- [D1–2](research/rust-ecosystem.md) favor testing Tokio, rusqlite and FTS5 first. [G1](research/gui-frameworks.md) favors a GTK4 comparison baseline. SQLCipher, rusqlite and FTS5 are in the [storage library](decisions/ADR-0003-storage.md).
- Prefer provider-native adapters for richer labels and delta semantics despite verification and maintenance cost. IMAP-only simplifies onboarding but loses these guarantees. Test generic fallback explicitly. [B2](research/booking.md) bounds what the desktop can promise.

## User decisions
1. Resolved for initial work by ADR-0001. Storage implemented under ADR-0003. [Synthetic control IPC](decisions/ADR-0004-synthetic-daemon.md) implemented. Mail is read through [mail.sock](design/ipc.md#mailsock), and the [window](design/user-interface.md#what-is-built) is a program of its own.
2. [Application-managed encryption](decisions/ADR-0002-encryption.md) required. Offline recovery implemented. Recovery UX and locked-session sync remain open.
3. Choose distribution license and OAuth registration owner. Recommend personal synthetic validation before public consent review.
4. [Protocol trials](research/protocol-trials.md) complete. Choose first live provider separately.
5. Define whether booking prevention covers external writers. Decide hosting ownership and exposure separately. Keep public deployment blocked.
