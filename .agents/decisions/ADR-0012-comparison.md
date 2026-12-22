# ADR-0012 • Finding changes without QRESYNC

2026-12-22. Accepted. The user approved all three decisions of the [proposal](../design/uid-comparison.md) and the start of the work ("yes").

## Decision

1. **The adapter contract gets a comparison.** An adapter can ask for the stored messages, in the order of their IDs, and returns only what differs. UIDs in IMAP message IDs are padded to ten digits so that they sort. No schema change. This amends [ADR-0009](ADR-0009-adapter-contract.md).
2. **QRESYNC is used only where the server confirms it** with an ENABLED line, as RFC 7162 asks. iCloud does not, so it is synced with CONDSTORE and comparisons.
3. **Intervals:** where nothing but a comparison shows changed flags, one runs every 10 minutes. Servers with CONDSTORE get one a day as a safety net.

## Consequences

- Each IMAP folder that was synced before is scanned once more, because its cursor and its IDs have the old form. A change still queued there is handed to the user, as after every scan.
- On a server with neither extension, a flag changed on another device can take 10 minutes to show. New mail and deletions show at the next poll.
- iCloud is slower than it could be if its QRESYNC works. Only a test account can tell.

Rollback: revert the code. The older version does not know the new cursors and scans every folder once.
