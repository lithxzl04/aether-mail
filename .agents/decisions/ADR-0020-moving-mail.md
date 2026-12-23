# ADR-0020 • Archiving and deleting mail

2026-12-23. Accepted. The user approved the [proposal](../design/moving-mail.md), with other answers than recommended to points 1 and 3.

## Decision

1. **Delete moves a message into the trash.** The user also wants a separate action that deletes for good. It is not approved to be built yet and gets its own proposal.
2. **Any program of the user may archive a message or move it into the trash** while Aether is unlocked, through `mail.sock`. No other moves.
3. **If an account has no archive folder, Aether creates `Archive`** when it first needs it. A missing trash is not created.
4. **A move is sent 10 seconds after it was asked for.** Until then it can be taken back.
5. **A move is never sent twice by itself.** If it is unclear whether it arrived, Aether only looks. After three looks that still find the message in the inbox, it gives up and tells the user.
6. **IMAP servers without `MOVE` are refused** for now.

## Consequences

- A program of the user could move all mail into the trash. The provider then removes it for good after 7 to 30 days ([D41](../research/protocol-trials.md#d41--moving-mail)).
- One key press can add a folder to the account that all mail programs show.
- Archiving and deleting probably do not work on iCloud until copying and removing is built.
- After a given-up move, asking again while the server still works on the first one can leave two copies.

Rollback: remove the questions from `mail.sock`. The profile does not change its version. An older Aether refuses a move that it finds in the queue. A created folder stays.
