# Calendar • 2026-12-22

K1 Medium, [S11–13,117](references.md). Radicale advertises CalDAV/CardDAV and plugins, a candidate synthetic fixture server. DAVx5 separates DAV and calendar processing libraries on Android. EteSync points to Etebase, which advertises end-to-end encryption. Neither Android lifecycle nor an encrypted backend establishes interoperable provider scheduling. Verify discovery, sync-token support and scheduling independently. No reuse of copyleft code.

K2 Proposed from [P6](protocols.md). Preserve UID, organizer, SEQUENCE, original recurrence ID, TZID, VTIMEZONE, floating and date-only values. Expand bounded windows from DTSTART with RRULE and RDATE minus EXDATE, apply detached overrides including moved instances. Recompute after zone changes. Detect stale invites before emitting RSVP, reconcile schedule tags and server-generated replies. Test DST gaps/folds, all-day exclusive ends, cancelled exceptions and simultaneous organizer edits.
