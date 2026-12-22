# ADR-0019 • Marking mail as read and starring it

2026-12-23. Accepted. The user chose the recommended answer to all three questions of the [proposal](../design/changing-mail.md).

## Decision

1. **Any program of the user may mark mail as read or unread and star it** while Aether is unlocked, through `mail.sock`. Only the flags `$seen` and `$flagged`. Deleting, moving and sending mail need a decision of their own.
2. **A message counts as read as soon as it is opened** in the window.
3. **A flag change never holds up later ones for good.** One that waited during a new scan of its folder is sent afterwards. One that three checks could not confirm is given up. It is not sent twice, and the user is told how many changes did not arrive.

## Consequences

- Another program of the user can change these flags. Both can be undone.
- The mail server and other mail programs learn when a message was opened in Aether. The sender does not.
- Point 3 replaces the rule that a blocked or unconfirmed change waits for the user. That rule comes from [D21](../research/protocol-trials.md) and still makes sense for changes that cannot be repeated safely.
- A change that was given up can still take effect late. The next sync shows it.

Rollback: remove the two questions from `mail.sock`. The profile does not change its version.
