# Aether

Aether is an early-development Linux mail client written in Rust. A local daemon handles sync and sending, and keeps mail and drafts in an encrypted profile. The GTK window supports multiple accounts, plain-text and HTML reading, replies, forwards, and attachments. Calendars can be read from a secret link.

The window runs without network access and blocks scripts in HTML mail, and all remote content except pictures. The daemon loads the pictures of a mail that you open, so **its sender can learn that and when you read it, and your internet address**. Pictures in the spam folder and invisible ones are not loaded. The daemon supports IMAP with SMTP and JMAP for opt-in testing. Gmail has been exercised in a limited trial. Use `aetherd serve --sync` to connect test accounts and send mail. The synthetic demo below needs no mail account or credentials. Calendars are downloaded with `--sync` too, every 30 minutes, and only over HTTPS from public servers. [Connection design](.agents/design/connections.md) · [Calendar design](.agents/design/calendar.md) · [Offline UI preview](.agents/design/mail-preview.html)

## Development on x86_64 Linux

Use Nix with flakes enabled. Nix copies the tracked files to its store, so run `git add -N` on a new file before Nix needs it. Do not use `path:.`, which copies everything in the folder, including build output and private files.

```sh
nix develop -c cargo test --workspace --locked
nix flake check
nix build --no-link
nix develop -c cargo audit
```

The flake checks formatting, Clippy, tests and the release package build with frozen Cargo resolution. The audit refreshes RustSec separately over the network. To build on another disk, set `build.target-dir` in `.cargo/config.toml`, which Git ignores.

See [design](.agents/architecture.md) and [test limits](.agents/testing/sync-scenarios.md).

## Run the synthetic daemon

The integration test runs the full lifecycle in temporary directories and needs no credentials.

```sh
nix develop -c cargo test --locked -p aetherd
```

For manual testing, run these commands in one terminal. The subshell isolates both XDG paths. Use only the disposable test phrase shown below. `--synthetic` adds two invented accounts. `init` prints a recovery code, and `confirm` checks that you have it. Here it goes straight from one to the other, because the profile is thrown away.

```sh
(
  set -e
  package=$(nix build --no-link --print-out-paths)
  export XDG_RUNTIME_DIR="$(mktemp -d)"
  export XDG_DATA_HOME="$XDG_RUNTIME_DIR"
  printf '%s\n' fixture | "$package/bin/aetherd" init | "$package/bin/aetherd" confirm
  "$package/bin/aetherd" serve --synthetic &
  server=$!
  sleep 1
  "$package/bin/aetherd" status
  printf '%s\n' fixture | "$package/bin/aetherd" unlock
  "$package/bin/aetherd" status
  sleep 4
  "$package/bin/aetherd" status
  "$package/bin/aetherd" lock
  "$package/bin/aetherd" stop
  wait "$server"
)
```

Account 1 should reach `synced@1` while account 2 backs off twice. Both should then reach `synced@1`. Each control command exits independently. The daemon remains unlocked until explicit lock, stop or process exit, or until a screen is locked or the computer sleeps. It hears about both from logind on the system bus and does not unlock without it. The temporary profile stays under the generated directory until system cleanup. No service is installed. See [control protocol](.agents/design/ipc.md).

## Try the window

Run this from your Linux desktop session. It starts a separate daemon, window and throwaway profile with 5,000 invented messages in each of two accounts. The passphrase is `fixture`.

```sh
(
  set -e
  package=$(nix build --no-link --print-out-paths)
  case "${WAYLAND_DISPLAY-}" in
    ''|/*) ;;
    *) export WAYLAND_DISPLAY="$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ;;
  esac
  export XDG_RUNTIME_DIR="$(mktemp -d)"
  export XDG_DATA_HOME="$XDG_RUNTIME_DIR"
  printf '%s\n' fixture | "$package/bin/aetherd" init | "$package/bin/aetherd" confirm
  "$package/bin/aetherd" serve --synthetic 5000 &
  server=$!
  trap '"$package/bin/aetherd" stop >/dev/null 2>&1 || kill "$server" 2>/dev/null || true; wait "$server" || true' EXIT
  for attempt in $(seq 100); do
    [ -S "$XDG_RUNTIME_DIR/aether/control.sock" ] && break
    sleep 0.1
  done
  [ -S "$XDG_RUNTIME_DIR/aether/control.sock" ]
  nix develop -c dbus-run-session -- "$package/bin/aether"
)
```

The window requires Linux user namespaces for network isolation. Buttons show their shortcut when you hover over them, and `?` lists all keys.

- **Switch inboxes.** Click an account in the sidebar or use `Ctrl+1` and `Ctrl+2` for the first two inboxes. `Ctrl+0` opens **All inboxes**, where each message shows its account. Use `Shift+S` or the sort menu to change the order.
- **Organize mail.** Marking as read, starring, archiving and deleting all work on the invented mail. In the trash and archive, `i` returns a message to the inbox. In the trash, `d` deletes it for good. **Synthetic beta** refuses changes so you can see how failures are reported.
- **Read and save attachments.** **The Weekly Letter** has HTML and invented attachments. Use `v` to switch between HTML and plain text, `b` between darkened and original colours, or `a` to list attachments. `Enter` saves the selected attachment to your Downloads folder. Pictures appear by themselves while a mail is shown as HTML. Use a matching window and daemon for them.
- **Compose with files.** **Attach** or `Ctrl+O` opens the local file picker. Select one or more files and choose **Attach selected**. You can also choose **Type a path** or drag files into the composer.
- **Write in your own editor.** **Editor** or `Ctrl+E` opens the text in `$VISUAL` or `$EDITOR`, in a terminal of its own. `$TERMINAL` chooses the terminal, or else it is `foot`, `kitty` or `alacritty`. Neovim and Vim save every change by themselves. With other editors Aether keeps what you save. The file stays in memory that is never swapped out, and the editor has no network. What you copy or delete can still reach your clipboard history.

- **Read a calendar.** Many providers have a secret link for a calendar. **Coming days** in the sidebar, then `a`, adds one, and the next 30 days are listed there. The throwaway daemon above downloads nothing, because that needs `--sync`.

## Storage tests

```sh
nix develop -c cargo test --locked -p aether-storage
```

SQLCipher may report page authentication errors during deliberate wrong-key tests. Check the final test result. Use only synthetic profiles. The [storage contract](.agents/design/encrypted-storage.md) covers key handling and limits. Anyone with the recovery code can open the profile. Keep it separate from the database and backups. A passphrase change alone cannot revoke that code.

The Nix build vendors locked Cargo sources, links the Nix packages of SQLCipher, libdbus, GTK 4 and WebKitGTK and checks the libraries. The output contains aetherd, the window `aether`, Rust library artifacts, an entry and an icon for the launcher, and the [SQLCipher notice](crates/storage/SQLCipher-LICENSE.md).
