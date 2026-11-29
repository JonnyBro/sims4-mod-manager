{
  description = "The Sims 4 Mod Manager Linux: install and manage The Sims 4 mods";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { self, nixpkgs, rust-overlay }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];

      forAllSystems =
        f:
        nixpkgs.lib.genAttrs systems (
          system:
          f (
            import nixpkgs {
              inherit system;
              overlays = [ rust-overlay.overlays.default ];
            }
          )
        );
    in
    {
      packages = forAllSystems (pkgs: rec {
        sims4-mod-manager = pkgs.callPackage ./nix/package.nix {
          rustPlatform =
            let
              toolchain = pkgs.rust-bin.stable.latest.minimal;
            in
            pkgs.makeRustPlatform {
              cargo = toolchain;
              rustc = toolchain;
            };
        };
        default = sims4-mod-manager;
      });

      apps = forAllSystems (pkgs: rec {
        sims4-mod-manager = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.sims4-mod-manager}/bin/sims4-mod-manager";
        };
        default = sims4-mod-manager;
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.callPackage ./nix/dev-shell.nix { };
      });

      overlays.default = final: prev: {
        sims4-mod-manager = self.packages.${final.stdenv.hostPlatform.system}.sims4-mod-manager;
      };

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
