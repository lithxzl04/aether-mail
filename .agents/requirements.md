# Requirements trace • PROJECT.md §§1–13 control

|ID|Acceptance outcome|Verification|
|---|---|---|
|R1 Mail|Unified and account views, Gmail, Outlook/M365, iCloud, Fastmail, generic IMAP/SMTP and JMAP where available. OAuth and app passwords. Threading, folders, labels, filters, FTS, drafts, attachments, notifications, safe HTML and text.|[Matrix](testing/provider-matrix.md), synthetic inbox and privacy tests|
|R2 Sync|Local reads, offline composition and organization, durable outbox, independent bidirectional incremental background workers with GUI closed, push where available, recovery, bounded configurable bandwidth and concurrency, recent/unread priority, lazy downloads, diagnostics. No lost intent or blind resend.|[Scenarios](testing/sync-scenarios.md)|
|R3 Calendar|Multiple accounts, CalDAV, Google and Microsoft CRUD, recurrence, zones, invitations, RSVP and availability.|[Calendar](research/calendar.md)|
|R4 Booking|Free shareable links, duration, buffers, windows and double-booking prevention. Self-hostable without mandatory paid subscription. No mail dependency.|[Concurrency and guarantee gap](research/booking.md)|
|R5 Interaction|Assignable contextual commands, Ctrl+K, Vim navigation, conflict checks, fast switching, full mouse parity, editor recovery, named and custom themes, desktop preference and accessible compact layout.|[UX](design/ux.md)|
|R6 Platform|Rust-native Linux, Nix reproducibility, application-managed encryption at rest, safe credentials and content, no mandatory telemetry, bounded work on target machine.|[Security](design/security.md), [benchmarks](testing/benchmarks.md)|

Engineering and approval criteria remain in [PROJECT](../PROJECT.md) and [operations](../AGENTS.md). No requirement waived by implementation order.
