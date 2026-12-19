{
  description = "Keyveil development tools";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      fonts =
        pkgs:
        let
          archive = pkgs.fetchurl {
            url = "https://seed.line.me/src/images/fonts/LINE_Seed_JP.zip";
            hash = "sha256-dcAUTLEHbqH+XJvwgTljM9QLbUtmxfgSYE6sLAh/T0g=";
          };
          bundle = pkgs.runCommand "keyveil-fonts" { } ''
            mkdir -p "$out/licenses"
            cp ${./nix/font-licenses}/* "$out/licenses/"
            ${pkgs.unzip}/bin/unzip -p ${archive} '*/Desktop/OTF/LINESeedJP_OTF_Rg.otf' > "$out/LINESeedJP_OTF_Rg.otf"
            ${pkgs.unzip}/bin/unzip -p ${archive} '*/OFL.txt' > "$out/licenses/LINE-Seed-JP"
            cp ${pkgs.plemoljp}/share/fonts/truetype/PlemolJP-Regular.ttf "$out/"
          '';
        in
        {
          KEYVEIL_FONT = "${bundle}/LINESeedJP_OTF_Rg.otf";
          KEYVEIL_CODE_FONT = "${bundle}/PlemolJP-Regular.ttf";
          licenses = "${bundle}/licenses";
        };
      runtimeLibraryPath =
        pkgs:
        pkgs.lib.makeLibraryPath (
          with pkgs;
          [
            wayland
            libxkbcommon
            vulkan-loader
            fontconfig
          ]
        );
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
          default = pkgs.callPackage ./nix/package.nix {
            fontPaths = fonts pkgs;
            runtimeLibraryPath = runtimeLibraryPath pkgs;
          };
          preview = pkgs.callPackage ./nix/package.nix {
            preview = true;
            runtimeLibraryPath = runtimeLibraryPath pkgs;
            fontPaths = fonts pkgs;
          };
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
            inherit (fonts pkgs) KEYVEIL_FONT KEYVEIL_CODE_FONT;
            LD_LIBRARY_PATH = runtimeLibraryPath pkgs;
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
