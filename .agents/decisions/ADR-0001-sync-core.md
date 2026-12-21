# ADR-0001 • Local sync authority and initial implementation

Accepted direction, 2026-12-22. User approved the [architecture review](../architecture.md) and explicitly selected “Nix environment, Rust workspace and synthetic sync recovery tests”.

A GUI-owned worker would stop on window exit. Plan a service with a single coordinated writer, pure core and local UI. Evaluate shared SQLite and a Unix socket as proposed. Keep booking independent. [Y1–2](../research/synchronization.md) motivate per-scope checkpoints, since provider cursors have different validity domains. A local revision must advance on reset even if a provider reuses a token.

Implement only the dependency-free core and synthetic checks now. Avoid empty daemon and UI packages. The storage design still needs confidentiality review, process crash tests and proof that data changes and revisions commit together. Compare IPC and GUI alternatives before adoption. No external services, release license, OAuth ownership, major runtime dependencies or deployment authorized here.

Verify through [T2](../logs/index.md). Revisit if adapters cannot map their state to independent scopes. No durable format exists to migrate.
