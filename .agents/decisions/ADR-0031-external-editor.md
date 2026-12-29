# ADR-0031 • Writing in an external editor

2026-12-29. Accepted. The user approved the [proposal](../design/external-editor.md) as recommended ("clean up, then build the editor"), with Neovim as the editor of the Gmail trial.

## Decision

1. **The text of a draft can be opened in the user's editor,** in a terminal of its own, with `Ctrl+E` or **Editor**. `$VISUAL` or `$EDITOR` names the editor, `$TERMINAL` or the first of `foot`, `kitty` and `alacritty` the terminal. They are split into words and never given to a shell.
2. **The file is in a `ramfs`** in the window's own mounts. It is never swapped out, and other programs do not see it in the usual way. State, cache and temporary files of the editor go there too. Settings and plugins are used as they are.
3. **Neovim and Vim save after every change.** With other editors Aether keeps what the user saves.
4. **A lock, a crash or the end of the window ends the editor.** What it saved before is in the encrypted draft.
5. **Send, Back and Throw away wait** until the editor is closed.
6. **A terminal inside the window** (VTE) was not chosen. It can replace the separate one later.

No new package, no new profile version, and no change to `mail.sock` or the daemon.

## Consequences

- **The editor has no network,** because it inherits that from the window.
- **Any program of the user** that looks for the file on purpose can read it while the editor is open, as with all mail while Aether is unlocked ([ADR-0018](ADR-0018-reading-mail.md)).
- **What leaves the editor is not covered:** the clipboard and its history, and plugins that write to places of their own.
- **One use of `unsafe` more,** for the system call that ends the terminal together with the window.
- Terminals that hand their work to a program that already runs do not work.

Rollback: revert the commits. Nothing is stored for any of it.
