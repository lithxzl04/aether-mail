# ADR-0032 • Dark mail

2026-12-29. Accepted. The user approved the [proposal](../design/dark-mail.md) ("Build dark mail. As proposed, with the b key; no rollout or push yet").

## Decision

1. **Designed mail is darkened** with WebKit's own filter, `-apple-color-filter: apple-invert-lightness()`. It changes the colours of text, backgrounds and borders one by one, and leaves pictures alone. It needs the feature `ColorFilter`, which Aether turns on.
2. **A mail that fits to a dark window already stays as it is.** WebKit draws each mail that may be one before it is seen, and Aether measures how light it is.
3. **`b`** and **Original colours** in the menu **…** show the open mail in the colours of its sender, on white.
4. **Without the filter,** mails with colours are shown on white and the others on the dark page. The feature is not documented and can go with any update of WebKit.
5. **JavaScript stays off.** Changing the colours with a script, or in the HTML by ourselves, was not chosen.

No new package, no new profile version, and no change to `mail.sock` or the daemon.

## Consequences

- Colours of brands change. A dark bar at the top of a light mail became light too, until [ADR-0033](ADR-0033-remote-pictures.md).
- A mail can use the filter in its own styles too. That can make it ugly, and nothing else.
- With every update of WebKit the [trial](../design/dark-mail.md#built) has to be repeated.

Rollback: revert the commit. Nothing is stored for any of it.
