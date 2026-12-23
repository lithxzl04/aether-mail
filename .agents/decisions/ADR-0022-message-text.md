# ADR-0022 • The text of messages

2026-12-23. Accepted. The user approved the [proposal](../design/message-text.md) as recommended.

## Decision

1. **`mail-parser` 1.0.6 or later reads mail,** with `full_encoding`. It is a new dependency and brings 7 packages. Input is limited to 1 MiB, it runs on a thread of its own, and a panic only costs that message its text.
2. **Aether keeps the text of all mail and the HTML of the last 90 days.** HTML of older mail is fetched when the message is opened. Attachments are listed and never downloaded by themselves.
3. **Schema v9.** Accounts, waiting changes and outgoing mail stay. Synced mail is deleted from the profile and fetched again. The old profile is kept as a copy for 7 days, under the rules of [ADR-0014](ADR-0014-migration-copy.md). Version 8 kept none. Moves and deletions that wait in the copy are given up there, so that going back deletes nothing.
4. The text is fetched after the list, newest first, and a message that is opened goes to the front. Changes of the user go before both.

## Consequences

- `cargo audit` does not know the security notices of `mail-parser`. They have to be read on [its own page](https://github.com/stalwartlabs/mail-parser/security/advisories) at every update and before every release.
- The library is young, and part of it is `unsafe` code that runs in the daemon, which holds the key. A process of its own for the parser stays possible.
- The profile grows with the mailbox. How much is measured with the first test account.
- An older Aether cannot open the new profile.

Rollback: before the first unlock with v9, install the older Aether. After it, go back to the copy as in [ADR-0014](ADR-0014-migration-copy.md). The library is used in one module only and can be replaced there.
