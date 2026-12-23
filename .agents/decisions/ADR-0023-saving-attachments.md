# ADR-0023 • Saving attachments

2026-12-24. Accepted. The user approved the [proposal](../design/saving-attachments.md) as recommended.

## Decision

1. **A key saves an attachment into the download folder,** without a question. Nothing is overwritten and nothing is opened.
2. **The daemon fetches it, the window writes it.** The content goes over `mail.sock` in pieces of at most 1000 KiB. The daemon never writes a file of the user.
3. **The login may go to `fastmailusercontent.com` and what is below it,** only for accounts at `fastmail.com`. This is written into the code, needs HTTPS on the usual port, and follows no redirect. For every other account the [rule for the login](../design/connections.md#jmap-discovery-and-login) stays as it was.

No new package and no new profile version.

## Consequences

- For the first time the window puts mail on the disk in the open. A saved file is not encrypted and stays after a lock.
- Any program of the user can fetch attachments while Aether is unlocked, as it can read all mail ([ADR-0018](ADR-0018-reading-mail.md)). New is that this causes traffic.
- One more place sees the token of a Fastmail account. It belongs to the same provider. That Fastmail needs it is known from others and was not tried ([D47](../research/protocol-trials.md#d47--attachments-over-jmap)).
- Opening files and the pictures inside a mail (`cid:`) stay out. Each needs a proposal of its own.

Rollback: remove the two questions from `mail.sock`, the key and the exception for Fastmail. The profile does not change. Files that were saved stay where they are.
