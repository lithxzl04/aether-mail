# ADR-0028 • The look of the window, and the order of the list

2026-12-26. Accepted. The user asked for a nicer window, "sorted", and an icon for the launcher, and then chose from the layouts, meanings and colours that an agent proposed. The [design](../design/user-interface.md#the-look) has the details.

## Decision

1. **The mailboxes stay visible at the side.** The list or the open mail has the rest. An open mail takes the place of the list. In a window below 800 pixels only one of the two is shown. Three panes were offered and not chosen.
2. **Tidy:** the line with all keys at the bottom is gone. `?` shows them on a page of their own. Buttons stand in groups and have icons from the user's theme, or words if the theme lacks one.
3. **The list can be sorted** by time, unread first, by sender and by subject. `mail.sock` gets `by` in the question `order`. Without it nothing changes for a program that knows the old question.
4. **Neutral dark colours with one accent** replace Gruvbox. Other themes stay for later, as PROJECT asks for them.
5. **Aether has an icon and an entry for the launcher.** The package installs both.

No new package and no new profile version.

## Consequences

- The order is forgotten when the window closes, because the window writes nothing to the disk but saved attachments ([ADR-0023](ADR-0023-saving-attachments.md)).
- With unread first, a mail that was just read stays in its place until the mailbox is opened again. Otherwise the next one could not be reached with one key.
- Sorting reads every mail of the mailbox each time ([measured](../design/user-interface.md#the-look)).
- The launcher starts the window, not the daemon. How the daemon starts with the session is not decided.

Rollback: revert the commits. Nothing is stored for any of it.
