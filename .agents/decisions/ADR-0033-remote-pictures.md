# ADR-0033 • Pictures from the internet

2026-12-29. Accepted. The user chose "Always" and then approved the [proposal](../design/remote-pictures.md) ("Build as proposed. All five steps, both exceptions and the changed rules; no rollout or push yet").

## Decision

1. **Pictures of an open mail are loaded without asking.** Fonts, style sheets, videos and scripts stay blocked. This changes PROJECT.md §11 and AGENTS.md, and it replaces "everything remote is blocked" in [ADR-0017](ADR-0017-user-interface.md) for pictures.
2. **The daemon loads them, and the window keeps having no network.** The daemon puts numbers in the place of the addresses. The window can only ask for a number, so a hostile mail that takes over WebKit reaches no address of its own.
3. **Only HTTPS on the public internet,** without cookies, with limits for size, time and number. An address in the home network, on this computer or in a VPN is refused after the lookup of its name and after each redirect.
4. **Not loaded:** pictures that the mail makes invisible, and all pictures of mails in the spam folder.
5. **They are kept in the memory of the window** until a lock, and never in the profile.
6. **Dark backgrounds stay dark** in darkened mail ([ADR-0032](ADR-0032-dark-mail.md)), so that white logos can be seen.
7. **Attached pictures appear by themselves** in the same way. This replaces the action and the key of [ADR-0029](ADR-0029-attached-images.md).

No new package and no new profile version. `mail.sock` gets one question and one optional field, so a window and a daemon of different versions still work together, without pictures.

## Consequences

- A sender learns that, when and how often a mail was opened, and the user's internet address. That cannot be taken back.
- There is no switch and no choice for each sender, because Aether has no place for settings yet.

Rollback: revert the commits, and the words in PROJECT.md §11 and AGENTS.md with them. Nothing is stored for any of it.
