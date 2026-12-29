# Writing in an external editor • approved • 2026-12-29

Approved as recommended in [ADR-0031](../decisions/ADR-0031-external-editor.md), and [built](#built). [ADR-0026](../decisions/ADR-0026-writing-mail.md) had left this to a proposal of its own. It covers the external editor in [PROJECT](../../PROJECT.md) and R5. It needs **no new package, no new profile version and no change to `mail.sock`**. Only the window changes. Evidence: [G6](../research/gui-frameworks.md#g6--what-an-editor-leaves-of-a-draft--2026-12-24) and [G7](../research/gui-frameworks.md#g7--an-editor-that-leaves-nothing-on-the-disk--2026-12-29).

## In short

`Ctrl+E` on the page for writing opens the text in Neovim, in a terminal window of its own. Every change is in the encrypted draft within a second. Closing the editor brings the text back into Aether, where the mail is sent as now.

## Problem

An editor needs a file, and a file is a draft in the open. Three things made this hard:

- **Editors leave copies.** Neovim keeps swap files and a history in the home folder (G6).
- **Even a file in memory can end up on the disk,** because the kernel swaps memory out. The swap file of the laptop is not encrypted.
- **A lock comes without a warning.** The daemon locks at once, and what is not stored by then is lost.

## Proposal

### 1. A folder that only the editor sees

The window already lives in a private space of its own, without a network. There it makes a folder in memory of a kind that is never swapped out (`ramfs`). It holds the file `mail.txt` and everything the editor writes beside it. The kernel ends the editor together with the window, also in a crash, and then the folder is gone.

The editor inherits this space. Two things follow, both good to know:

- **It has no network.** No plugin can send a draft away, for example to an AI service. It also means that such plugins do not work there.
- **Settings and plugins of the user work.** Only the folders for state and cache are replaced.

### 2. Which editor and which terminal

- **Editor:** `$VISUAL`, or else `$EDITOR`. It is split into words and never given to a shell.
- **Terminal:** `$TERMINAL`, or else the first of `foot`, `kitty`, `alacritty`.
- **Neither is there,** or the editor ends at once with an error: the page says so and the text stays in the ordinary field.
- **Only the text** goes to the editor. Addresses, subject and files stay on the page and can be changed meanwhile.

Editors with a window of their own, such as VS Code, do not work. They hand the file to a program that is already running, which cannot see the private folder.

### 3. Nothing gets lost

- **Before the start** the draft is stored.
- **While writing** the window notices each time the editor saves, and stores the draft within a second. Neovim and Vim get one more command, so that they save after every change. A lock then costs a second at most, as now.
- **Other editors** save when the user does. The page says "Stored when nano saves".
- **At a lock** the editor's terminal is closed and the folder is emptied.
- **After the end** the text is in the field again, as one step that `Ctrl+Z` takes back. So a mail that was ruined in the editor is not lost either.
- **Send waits** until the editor is closed. A mail cannot leave while half of it is somewhere else.
- **The same draft in two windows** works as today: the second one gets its own copy.

### 4. What it cannot protect

- **Another program of the user** can read the text if it looks for it on purpose, as it can read all mail while Aether is unlocked ([ADR-0018](../decisions/ADR-0018-reading-mail.md)).
- **The memory of the editor** can be swapped out, like that of the text field today.
- **A plugin that writes to a place of its own** can leave a copy there. Aether cannot know all of them.
- **The terminal** may keep what scrolled by, until it is closed.

## Other ways

|Way|Why not now|
|---|---|
|**A terminal inside Aether's window** (VTE)|One window, no question which terminal, and it would suit other desktops better. But it is a new system library and a new package. Everything else here would stay the same, so it can replace the separate terminal later|
|A file in `$XDG_RUNTIME_DIR`|Works with every editor, also VS Code. But the text can end up on the disk in the open: in the trial all of it did|
|Freeze the editor at a lock and go on afterwards|Nothing would close. But the draft would stay readable in memory while Aether says that it is locked|
|Vim keys in Aether's own text field|No file at all. But it is not Neovim, without its settings and plugins|

**The strongest argument against the proposal:** some terminals hand their work to a program that already runs, like `gnome-terminal` and `footclient`. They would not find the file. Then the page can only say that this terminal does not work.

## Order of work

1. **The private folder and the way there and back:** start, noticing what was saved, storing, the end, a lock, a crash of the window. Tests with a small invented editor that saves, crashes, hangs, writes 10 MB or removes the file.
2. **The page:** `Ctrl+E` and a button **Editor**, Send waits, the messages.
3. **A check on the invisible screen** with Neovim, Vim, Helix and nano, in foot and kitty: lock, kill and crash at every point. Afterwards the whole home folder is searched for the text. Vim and Helix have to be downloaded for that.

## Built

All three steps are done ([T80](../logs/index.md#t80--an-external-editor)), as proposed and with the recommended answers: a separate terminal, and Neovim saves after every change. The code is [editing.rs](../../crates/window/src/editing.rs) and the page in [writing.rs](../../crates/window/src/window/writing.rs).

**Tried with the real window** on an invisible dwl: Neovim, Vim, Helix and nano in `foot`, and Neovim in `kitty`. Each was opened, used, closed, locked, killed, and crashed together with the window. The text was complete every time, as far as the editor had saved it, and "opened and closed" changed nothing. Afterwards the text was in no file of the invented home and temporary folder. Neovim passed the same with a copy of the user's own settings and plugins.

**Different from the proposal, or found while building:**

- **Temporary files go into the private folder too** (`TMPDIR`). Vim writes the text there when it is sent through a filter.
- **Vim gets `-i NONE`,** because its history has no folder that can be moved.
- **A file that changed less than 50 ms ago is left alone** until the next look, or half of it could be taken. Aether looks four times a second.
- **Changes in the editor save without the plugins,** because one `autocmd` does not start others. So a plugin that removes spaces at the end of a line does not do so while one types.
- **An end of line** that the editor adds at the end is taken away again, unless it was there before.
- **More than 4 MB, or a text that is not UTF-8,** is not taken, and the page says so.
- **Closing Aether's window** with an open editor needs a second time.
- **Throw away** moved into the menu **…**, because the row of buttons became too long.
- **Half a screen:** Aether's window was cut off beside another one. GTK did not make it narrower than its wide layout, so the narrow one came too late. That was so before, and is corrected, because the editor opens right beside it.

**What to know:**

- **The clipboard is outside of all this.** Neovim with `clipboard=unnamedplus` copies everything that is deleted or yanked, and a clipboard history such as `cliphist` stores that on the disk. The same is true for text copied in Aether's own field.
- **nano and Helix** lose at a lock what was not saved in them. The page says that only saved text is kept.
- **An editor that ignores the end of its terminal** would go on until it is ended by hand. None of the four does.
- **The empty folder `aether-editor`** in `$XDG_RUNTIME_DIR` is only the place for the private one.

Not tried: `alacritty` and other terminals, a screen reader, and a text longer than a page.
