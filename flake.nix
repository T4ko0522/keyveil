{
  description = "Keyveil development tools";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs =
    { self, nixpkgs, ... }:
    let
      fonts =
        pkgs:
        let
          plexSource = "https://raw.githubusercontent.com/google/fonts/0b58fb370093f9a9f4ff785d94405710b79de67c/ofl/ibmplexsansjp";
          plex = pkgs.fetchurl {
            url = "${plexSource}/IBMPlexSansJP-Regular.ttf";
            hash = "sha256-Ny+LupXzhoVq5DXcDmnwjbHKwpvtUT2ZFxoK4tMHuio=";
          };
          plexLicense = pkgs.fetchurl {
            url = "${plexSource}/OFL.txt";
            hash = "sha256-fmsoGO29j2oBroBkHMjxalEIDQj7TlMr46C290rbB9o=";
          };
          openMono = pkgs.fetchurl {
            url = "https://github.com/anomalyco/openmono/releases/download/v1.002/OpenMono-1.002.zip";
            hash = "sha256-KwfTgROJPYysY5irBdJ/Ngq1BdCkE+sYNN8No97RYTs=";
          };
          bundle = pkgs.runCommand "keyveil-fonts" { } ''
            mkdir -p "$out/licenses"
            cp ${./nix/font-licenses}/* "$out/licenses/"
            cp ${plex} "$out/IBMPlexSansJP-Regular.ttf"
            cp ${plexLicense} "$out/licenses/IBM-Plex-Sans-JP"
            ${pkgs.unzip}/bin/unzip -p ${openMono} '*/ttf/OpenMono-Regular.ttf' > "$out/OpenMono-Regular.ttf"
            ${pkgs.unzip}/bin/unzip -p ${openMono} '*/OFL.txt' > "$out/licenses/OpenMono"
          '';
        in
        {
          KEYVEIL_FONT = "${bundle}/IBMPlexSansJP-Regular.ttf";
          KEYVEIL_CODE_FONT = "${bundle}/OpenMono-Regular.ttf";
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
      homeManagerModules.default = { pkgs, lib, ... }: {
        imports = [ ./nix/home-manager.nix ];
        services.keyveil.package = lib.mkDefault self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      };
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
