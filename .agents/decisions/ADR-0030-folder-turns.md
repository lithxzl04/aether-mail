# ADR-0030 • Nobody waits for the end of a round

2026-12-29. Accepted. The user approved the [proposal](../design/folder-turns.md) as written, steps 1 to 4 ("approve as written, build steps 1 to 4").

## Decision

1. **The inbox is looked at first, and `All Mail` last.** The other folders stay in the order of their names.
2. **What the user waits for goes first,** between two folders and between two pages of a scan: an opened message or a file, then changes and mail to send, then a look at the inbox if the last one is more than 30 seconds ago.
3. **Only a scan is interrupted,** and it always goes on by a page before the next interruption. An interruption never starts another scan.
4. **IMAP asks for a scan in parts of 1,000 messages.** What is on its way when something else comes in between is dropped and asked for again.
5. **The adapter contract** ([ADR-0009](ADR-0009-adapter-contract.md)) gets rule 13: a scan can be left between two pages without a new login.
6. **`All Mail` is kept for now.** Leaving it out needs its own decision.

No new package, no new profile version, and no change to `mail.sock` or the window.

## Consequences

- A change can be sent in the middle of the scan of another folder. It no longer waits a second for more changes then.
- A scan costs one request per 1,000 messages, and one more each time its folder is opened for it.
- A user who does something all the time slows a scan down.
- Trying it at Gmail, and giving the user's own Aether the new build, need the user's yes.

Rollback: revert the commits. Nothing is stored for any of it.
