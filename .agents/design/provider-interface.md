# Proposed adapter contract

[V1–4](../research/providers.md). Discover account capabilities, enumerate scopes, snapshot a bounded page, fetch changes, retrieve bounded content streams, mutate with preconditions, submit separately and optionally subscribe to hints. Calendar adapters expose resources, availability and scheduling capabilities separately.

Return opaque scoped cursors, stable identity guarantees, per-item outcomes, retry timing and typed failure classes including expired state, conflict, auth, quota, unsupported and unknown effect. Keep raw protocol details inside adapter. Never follow arbitrary continuation origins with credentials. Core owns retries, checkpoints and conflict policy. Cap each page at 125 changes or 1 MiB to start with, never block the runtime thread, and treat a cancelled mutation as unknown ([ADR-0005](../decisions/ADR-0005-lock-and-cancellation.md)). Simulate unsupported capabilities without dropping queued intent.
