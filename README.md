# Aether

Linux email and calendar client in early development. The Rust sync core, encrypted profile store and local daemon run against synthetic data. There is no GUI or live mailbox access yet.

## Development on x86_64 Linux

Use Nix with flakes enabled. The explicit path includes untracked sources before the first commit. Keep private files outside the project because Nix copies path inputs to its store.

```sh
nix develop path:. -c cargo test --workspace --locked
nix flake check path:.
nix build path:. --no-link
nix develop path:. -c cargo audit
```

The flake checks formatting, Clippy, tests and the release library build with frozen Cargo resolution. The audit refreshes RustSec separately over the network. Once sources are tracked, use the Git flake default by omitting `path:.`.

See [design](.agents/architecture.md) and [test limits](.agents/testing/sync-scenarios.md).

## Run the synthetic daemon

The integration test runs the full lifecycle in temporary directories and needs no credentials.

```sh
nix develop path:. -c cargo test --locked -p aetherd
```

For manual testing, run these commands in one terminal. The subshell isolates both XDG paths. Use only the disposable test phrase shown below. The synthetic initializer deliberately discards the recovery code.

```sh
nix build path:.
(
  export XDG_RUNTIME_DIR="$(mktemp -d)"
  export XDG_DATA_HOME="$XDG_RUNTIME_DIR"
  printf '%s\n' fixture | ./result/bin/aetherd init
  ./result/bin/aetherd serve &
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

Account 1 should reach `synced@1` while account 2 backs off twice. Both should then reach `synced@1`. Each control command exits independently. The daemon remains unlocked until explicit lock, stop or process exit. The temporary profile stays under the generated directory until system cleanup. No service is installed. See [control protocol](.agents/design/ipc.md).

## Storage tests

```sh
nix develop path:. -c cargo test --locked -p aether-storage
```

SQLCipher may report page authentication errors during deliberate wrong-key tests. Check the final test result. Use only synthetic profiles. The [storage contract](.agents/design/encrypted-storage.md) covers key handling and limits. Anyone with the recovery code can open the profile. Keep it separate from the database and backups. A passphrase change alone cannot revoke that code.

The Nix build vendors locked Cargo sources, links the system-independent Nix SQLCipher package and checks both libraries. The output contains aetherd, Rust library artifacts and the [SQLCipher notice](crates/storage/SQLCipher-LICENSE.md).
