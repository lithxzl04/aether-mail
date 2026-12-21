# Disposable SQLCipher probe

Run from the repository root. This uses the pinned Nix input and creates private temporary fixtures. No user database, provider connection, global install or application dependency is involved.

```sh
nix shell --impure --expr 'let p = (builtins.getFlake ("path:" + toString ./.)).inputs.nixpkgs.legacyPackages.x86_64-linux; in [ p.sqlcipher p.python3 ]' -c python3 experiments/storage/probe.py
```

Only the child SQLCipher process is killed. The script uses synthetic values in SQL sent over stdin. Do not adapt this key transport for production. Run with assertions enabled and a trusted temporary directory. See [findings](../../.agents/research/encrypted-storage.md) for scope.

## Rust linkage and plaintext control

The isolated workspace resolves the root flake.lock Nix input without adding database libraries to Aether. Run from the repository root.

```sh
cd experiments/storage
nix develop --impure --file shell.nix
cargo fmt --all -- --check
cargo test --locked
cargo test --locked --no-default-features
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --all-targets --no-default-features -- -D warnings
cargo tree --locked -e features -i libsqlite3-sys
cargo tree --locked --no-default-features -e features -i libsqlite3-sys
cargo audit
```

The default build must link libsqlcipher. The negative control must link libsqlite3. Inspect each executable reported by Cargo with ldd. The plain build deliberately writes a disposable unguarded control before verifying that the guarded profile is never created. The encrypted build deliberately triggers page authentication errors with a wrong key and plaintext input. Only synthetic keys may be used here.
