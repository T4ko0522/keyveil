{
  description = "Keyveil development tools";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      forLinux = nixpkgs.lib.genAttrs [
        "x86_64-linux"
        "aarch64-linux"
      ];
      formatter =
        pkgs:
        pkgs.writeShellApplication {
          name = "keyveil-fmt";
          runtimeInputs = with pkgs; [
            treefmt
            (pkgs.callPackage ./nix/flowmark.nix { })
            nixfmt
          ];
          text = ''
            exec treefmt --walk filesystem "$@"
          '';
        };
    in
    {
      homeManagerModules.default = import ./nix/home-manager.nix;
      packages = forLinux (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          default = pkgs.callPackage ./nix/package.nix { };
          preview = pkgs.callPackage ./nix/package.nix { preview = true; };
        }
      );
      formatter = forLinux (system: formatter nixpkgs.legacyPackages.${system});
      devShells = forLinux (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          default = pkgs.mkShell {
            packages = with pkgs; [
              cargo
              rustc
              rustfmt
              clippy
              deadnix
              nixfmt
              (pkgs.callPackage ./nix/flowmark.nix { })
              treefmt
            ];
          };
        }
      );
    };
}
