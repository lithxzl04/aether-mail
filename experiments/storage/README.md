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

## W9 inventory replacement

[replace.rs](tests/replace.rs) compares full reindexing with retaining equal bodies, each with immediate or deferred deletion. The default feature uses SQLCipher. Run from experiments/storage with private synthetic fixtures in /var/tmp (override with REPLACE_DIR).

```sh
nix develop --impure --file shell.nix
cargo test --locked --offline --test replace
REPLACE_EXTERNAL_ONLY=1 REPLACE_N=5000 REPLACE_BATCH=25 cargo test --release --locked --offline --test replace measure -- --ignored --nocapture
```

Unset REPLACE_EXTERNAL_ONLY to include contentless FTS. REPLACE_TEXT=uniform selects T13 text. Scan pages contain 125 messages. REPLACE_BATCH controls cleanup only. After case, index, reuse and deletion mode, columns give scan total, slowest page, publish, cleanup total, slowest cleanup batch and median search before and after cleanup (ms), then final main file size (MiB). See the [proposal](../../.agents/design/inventory-replacement.md).
