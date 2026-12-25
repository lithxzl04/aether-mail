# Aether

Linux email and calendar client in early development. The Rust sync core, encrypted profile store, local daemon and a first window run against synthetic data. The window shows mail as text or HTML, saves attachments, and writes and sends mail. Real accounts are not supported. `aetherd serve --sync` contacts the servers of [test accounts](.agents/design/ipc.md) and is the only way to send.

## Development on x86_64 Linux

Use Nix with flakes enabled. Nix copies the tracked files to its store, so run `git add -N` on a new file before Nix needs it. Do not use `path:.`, which copies everything in the folder, including build output and private files.

```sh
nix develop -c cargo test --workspace --locked
nix flake check
nix build --no-link
nix develop -c cargo audit
```

The flake checks formatting, Clippy, tests and the release library build with frozen Cargo resolution. The audit refreshes RustSec separately over the network. To build on another disk, set `build.target-dir` in `.cargo/config.toml`, which Git ignores.

See [design](.agents/architecture.md) and [test limits](.agents/testing/sync-scenarios.md).

## Run the synthetic daemon

The integration test runs the full lifecycle in temporary directories and needs no credentials.

```sh
nix develop -c cargo test --locked -p aetherd
```

For manual testing, run these commands in one terminal. The subshell isolates both XDG paths. Use only the disposable test phrase shown below. `--synthetic` adds two invented accounts. `init` prints a recovery code, and `confirm` checks that you have it. Here it goes straight from one to the other, because the profile is thrown away.

```sh
nix build
(
  export XDG_RUNTIME_DIR="$(mktemp -d)"
  export XDG_DATA_HOME="$XDG_RUNTIME_DIR"
  printf '%s\n' fixture | ./result/bin/aetherd init | ./result/bin/aetherd confirm
  ./result/bin/aetherd serve --synthetic &
  server=$!
  sleep 1
  ./result/bin/aetherd status
  printf '%s\n' fixture | ./result/bin/aetherd unlock
  ./result/bin/aetherd status
  sleep 4
  ./result/bin/aetherd status
  ./result/bin/aetherd lock
  ./result/bin/aetherd stop
  wait "$server"
)
```

Account 1 should reach `synced@1` while account 2 backs off twice. Both should then reach `synced@1`. Each control command exits independently. The daemon remains unlocked until explicit lock, stop or process exit, or until a screen is locked or the computer sleeps. It hears about both from logind on the system bus and does not unlock without it. The temporary profile stays under the generated directory until system cleanup. No service is installed. See [control protocol](.agents/design/ipc.md).

## Try the window

The window needs a running daemon. This makes a throwaway profile with 5,000 invented messages in each of two accounts. The passphrase is `fixture`.

```sh
nix build
(
  export XDG_DATA_HOME="$(mktemp -d)"
  printf '%s\n' fixture | ./result/bin/aetherd init | ./result/bin/aetherd confirm
  ./result/bin/aetherd serve --synthetic 5000 &
  sleep 1
  ./result/bin/aether
  ./result/bin/aetherd stop
)
```

Everything works with the mouse and with keys. The mailboxes are at the side. The buttons show their key when the pointer rests on them, and `?` lists all keys. `Shift+S` or the menu above the list changes its order. Marking as read, starring, archiving and deleting work on the invented mail too. `m` gives the keys to the mailboxes, and `a` there shows the accounts, where you can add and remove some. The two invented ones are not listed. In the trash and the archive, `i` moves a message back to the inbox. In the trash, `d` deletes it for good. The message "synthetic beta" refuses every change, so that you can see what the window says then. The mail of "The Weekly Letter" also comes as HTML, and `v` changes between that and its text. It has invented attachments too: `a` lists them, and `Enter` saves one into your real download folder. The window has no network connection, and it does not start if the kernel refuses to take it away (user namespaces must be allowed).

## Storage tests

```sh
nix develop -c cargo test --locked -p aether-storage
```

SQLCipher may report page authentication errors during deliberate wrong-key tests. Check the final test result. Use only synthetic profiles. The [storage contract](.agents/design/encrypted-storage.md) covers key handling and limits. Anyone with the recovery code can open the profile. Keep it separate from the database and backups. A passphrase change alone cannot revoke that code.

The Nix build vendors locked Cargo sources, links the Nix packages of SQLCipher, libdbus, GTK 4 and WebKitGTK and checks the libraries. The output contains aetherd, the window `aether`, Rust library artifacts, an entry and an icon for the launcher, and the [SQLCipher notice](crates/storage/SQLCipher-LICENSE.md).
