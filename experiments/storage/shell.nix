let
  lock = builtins.fromJSON (builtins.readFile ../../flake.lock);
  pkgs = import (builtins.fetchTree lock.nodes.nixpkgs.locked) {
    system = "x86_64-linux";
    config = {};
    overlays = [];
  };
in pkgs.mkShell {
  packages = with pkgs; [ cargo rustc rustfmt clippy cargo-audit pkg-config binutils ];
  buildInputs = with pkgs; [ sqlcipher sqlite ];
}
