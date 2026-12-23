{
  description = "Aether sync core";
  inputs.nixpkgs.url = "https://releases.nixos.org/nixos/unstable/nixos-27.05pre1143916.23bf3288d87f/nixexprs.tar.xz";

  outputs = { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      libraries = [ pkgs.sqlcipher pkgs.dbus pkgs.gtk4 pkgs.webkitgtk_6_0 ];
      # The tests start a private dbus-daemon.
      toolchain = with pkgs; [ cargo rustc rustfmt clippy pkg-config dbus.out ];
    in {
      devShells.${system}.default = pkgs.mkShell {
        buildInputs = libraries;
        packages = toolchain ++ [ pkgs.cargo-audit ];
      };

      packages.${system}.default = pkgs.stdenv.mkDerivation {
        name = "aetherd";
        buildInputs = libraries;
        cargoDeps = pkgs.rustPlatform.importCargoLock { lockFile = ./Cargo.lock; };
        nativeBuildInputs = toolchain ++ [ pkgs.rustPlatform.cargoSetupHook pkgs.wrapGAppsHook4 ];
        # Only the window needs GTK's files.
        dontWrapGApps = true;
        postFixup = ''wrapGApp "$out/bin/aether"'';
        src = pkgs.lib.fileset.toSource {
          root = ./.;
          fileset = pkgs.lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./crates ];
        };
        # The Cargo hook asks for a shared AWS-LC. Its names collide with the OpenSSL that
        # SQLCipher loads, so build the crate's own copy, which prefixes them.
        buildPhase = ''
          export AWS_LC_SYS_USE_SYSTEM=0
          cargo fmt --all -- --check
          cargo clippy --workspace --all-targets --frozen -- -D warnings
          cargo test --workspace --frozen
          cargo build --workspace --release --frozen
        '';
        installPhase = ''
          mkdir -p "$out/lib"
          cp target/release/libaether_{core,storage}.rlib "$out/lib/"
          install -Dm755 -t "$out/bin" target/release/aetherd target/release/aether
          install -Dm644 crates/storage/SQLCipher-LICENSE.md "$out/share/doc/aether/SQLCipher-LICENSE.md"
        '';
      };

      checks.${system}.core = self.packages.${system}.default;
    };
}
