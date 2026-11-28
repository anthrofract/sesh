{
  description = "Sesh: A TUI to manage jj workspaces, tmux sessions, and coding agents";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "aarch64-darwin"
        "aarch64-linux"
        "x86_64-darwin"
        "x86_64-linux"
      ];

      forAllSystems = nixpkgs.lib.genAttrs systems;

      mkSesh =
        pkgs:
        pkgs.rustPlatform.buildRustPackage {
          pname = "sesh";
          version = "0.1.0";
          src = self;
          cargoLock.lockFile = ./Cargo.lock;
        };
    in
    {
      packages = forAllSystems (
        system:
        let
          pkgs = import nixpkgs { inherit system; };
        in
        {
          default = mkSesh pkgs;
          sesh = mkSesh pkgs;
        }
      );

      overlays.default = final: prev: {
        sesh = mkSesh final;
      };
    };
}
