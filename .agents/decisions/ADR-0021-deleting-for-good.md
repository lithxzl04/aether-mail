# ADR-0021 • Deleting mail for good

2026-12-23. Accepted. The user approved the [proposal](../design/deleting-for-good.md), with another answer than recommended to point 2.

## Decision

1. **Only from the trash.** A message that is anywhere else cannot be deleted for good. In the inbox `d` keeps its meaning.
2. **Any program of the user may do it** while Aether is unlocked, through `mail.sock`, like every other change. The recommendation was to ask for the passphrase once per window.
3. **A message in the trash can be moved back to the inbox.** This is a third move besides the two of [ADR-0020](ADR-0020-moving-mail.md), under the same rules.
4. **The window can show other mailboxes than the inbox.** That is built first, because the other points need it.
5. As with a move, the server is told 10 seconds later, and until then it can be taken back. There is no question to confirm.

## Addition • 2026-12-23

After trying it, the user approved the same way back for the archive: a message in the archive can be moved to the inbox too, under the rules of point 3. The rest is unchanged. Deleting for good works only from the trash.

## Consequences

- A harmful program of the user can empty the mail for good. With ADR-0020 alone, 7 to 30 days were left to notice it in the trash. Now it is seconds.
- Removing one sensitive message takes a visit to the trash.
- IMAP servers without `UID EXPUNGE` refuse it. Aether never uses the plain `EXPUNGE`, which also removes what other programs have marked.
- Backups of the provider and copies in other mail programs are out of reach.

Rollback: remove the question from `mail.sock` and the key. The profile does not change its version. An older Aether refuses what it finds in the queue. A message that was deleted cannot be brought back.
