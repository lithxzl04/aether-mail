# ADR-0026 • Writing mail

2026-12-24. Accepted. The user approved the [proposal](../design/writing-mail.md) as recommended ("i approve"), to be built in its five steps.

## Decision

1. **Drafts are kept only on this computer,** in the encrypted profile.
2. **Any program of the user may write and send mail** through `mail.sock` while Aether is unlocked, under the rule of [ADR-0018](ADR-0018-reading-mail.md). A mail leaves 10 seconds after it was sent, and until then it can be taken back. This settles point 5 of [ADR-0007](ADR-0007-outgoing-mail.md).
3. **Files are attached by typing their path.** The window reads them, never the daemon.
4. **`lettre` builds the message,** with its feature `builder`. It adds `email-encoding`, `mime` and `quoted_printable`. This replaces "left out: the message builder" in ADR-0007.
5. **The profile changes to v10.** It only adds to v9, so no mail is fetched again. The copy of the old one is kept for 7 days ([ADR-0014](ADR-0014-migration-copy.md)).
6. **Aether files the sent copy over IMAP itself,** except where the server does. One switch per account.
7. **Only `serve --sync` sends.**

An external editor is not part of this and gets its own proposal.

## Composer file picker • 2026-12-27

The user approved adding a file picker. This extends decision 3. The Attach button and `Ctrl+O` open an in-app local file picker with multi-selection. Typed paths and drag-and-drop still feed the same draft attachment queue. The picker runs inside the existing window, with its portal restrictions and network isolation. File contents still go through the existing draft storage path.

## Consequences

- A harmful program of the user can write in the user's name. After 10 seconds nobody can take it back.
- A broken disk or a removed account takes its drafts with it.
- An older Aether refuses the changed profile.
- Sending is tried with local servers only. The Gmail account stays approved for reading ([ADR-0024](ADR-0024-first-hosted-account.md)).

Rollback: remove the questions from `mail.sock` and the pages. The added tables can stay empty. A mail that was sent stays sent.
