# ADR-0013 • Answers the IMAP parser rejects

2026-12-23. Accepted. The user approved all three decisions of the [proposal](../design/rejected-answers.md) and the start of the work ("yes, i approve").

## Decision

1. **The adapter asks for the subject header instead of ENVELOPE.** The text then comes with its length in front, so nothing in it can pass for an answer.
2. **A message that the server names but the adapter cannot read gets a placeholder.** It is stored as a normal message with a fixed text as its subject, and keeps its flags. This adds a rule to the adapter contract and amends [ADR-0009](ADR-0009-adapter-contract.md). No schema change.
3. **Where the UID is not certain, the folder stops,** as before. A wrong UID could make another message count as deleted.

## Consequences

- One odd flag or broken message no longer stops its folder.
- A placeholder stays until the folder is scanned again. The user sees that a message is there, but not what it is.
- Other rejected answers still stop the folder, because a skipped `VANISHED` would hide deletions.

Rollback: revert the code. Stored placeholders stay valid messages, and the older version keeps their flags up to date.
