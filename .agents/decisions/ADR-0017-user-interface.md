# ADR-0017 • GTK4 for the window

2026-12-23. Accepted. The user chose the recommended answer to both questions of the [proposal](../design/user-interface.md).

## Decision

1. **The window uses GTK4, without libadwaita.** Aether's own colour themes go into one style sheet.
2. **HTML mail is shown with WebKitGTK, behind two protections.** Everything remote is blocked (except pictures since [ADR-0033](ADR-0033-remote-pictures.md)), with scripts off and links not followed. The whole window also has no network. If the blocking rule cannot be loaded, no HTML is shown.

Work goes in the order of the proposal: how the window reads mail, then the list with plain text for the invented accounts, then HTML mail, then writing. WebKitGTK is added only for HTML mail.

## Consequences

- GTK and WebKitGTK are large C and C++ libraries that `cargo audit` does not cover. Updating nixpkgs becomes part of keeping Aether safe.
- With the Papirus icon theme GTK needs about 0.8 s to start on the development laptop. That is not solved.
- iced and Slint are not used.
- How the window reads mail, and what the profile has to store for it, is a separate decision.

Rollback: the window is a program of its own, so removing it does not touch the daemon or the profile.
