{
  description = "distage for Rust";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    # the minimum supported Rust version, for `nix develop .#msrv`
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { self, nixpkgs, rust-overlay }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      # Cargo.toml states the same version as `rust-version`
      msrv = "1.85.0";
    in
    {
      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          # python3 runs tools/mutants
          packages = [ pkgs.rustc pkgs.cargo pkgs.clippy pkgs.rustfmt pkgs.rust-analyzer pkgs.python3 pkgs.gnumake ];
          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
        };

        # the oldest toolchain the library is tested with: `nix develop .#msrv -c cargo test --workspace`
        msrv = pkgs.mkShell {
          packages = [ rust-overlay.packages.${pkgs.stdenv.hostPlatform.system}."rust_${builtins.replaceStrings [ "." ] [ "_" ] msrv}" ];
        };
      });
    };
}
