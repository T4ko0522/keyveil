{
  description = "Keyveil development tools";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
  inputs.home-manager = {
    url = "github:nix-community/home-manager/3c830b3ed879d0919da958ec9f3e30ab54e736bc";
    inputs.nixpkgs.follows = "nixpkgs";
  };
  inputs.microvm = {
    url = "github:microvm-nix/microvm.nix";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs =
    { self, nixpkgs, ... }:
    let
      hostPrograms = pkgs: {
        KEYVEIL_SYSTEMD_RUN_PROGRAM = "${pkgs.systemd}/bin/systemd-run";
        KEYVEIL_JOURNALCTL_PROGRAM = "${pkgs.systemd}/bin/journalctl";
        KEYVEIL_GIT_PROGRAM = "${pkgs.gitMinimal}/bin/git";
        KEYVEIL_FULL_GIT_PROGRAM = "${pkgs.git}/bin/git";
        KEYVEIL_GPG_AGENT_PROGRAM = "${pkgs.gnupg}/bin/gpg-agent";
        KEYVEIL_GPG_PROGRAM = "${pkgs.gnupg}/bin/gpg";
        KEYVEIL_SSH_PROGRAM = "${pkgs.openssh}/bin/ssh";
        KEYVEIL_SSH_ADD_PROGRAM = "${pkgs.openssh}/bin/ssh-add";
        KEYVEIL_SSH_KEYGEN_PROGRAM = "${pkgs.openssh}/bin/ssh-keygen";
        KEYVEIL_ID_PROGRAM = "${pkgs.coreutils}/bin/id";
        KEYVEIL_TIMEOUT_PROGRAM = "${pkgs.coreutils}/bin/timeout";
      };
      nixosPrograms = {
        KEYVEIL_SYSTEMCTL_PROGRAM = "/run/current-system/sw/bin/systemctl";
        KEYVEIL_SUDO_PROGRAM = "/run/wrappers/bin/sudo";
        KEYVEIL_AI_ASKPASS_PROGRAM = "/run/current-system/sw/bin/keyveil-ai-askpass";
        KEYVEIL_CHMOD_PROGRAM = "/run/current-system/sw/bin/chmod";
        KEYVEIL_CHOWN_PROGRAM = "/run/current-system/sw/bin/chown";
        KEYVEIL_CHGRP_PROGRAM = "/run/current-system/sw/bin/chgrp";
        KEYVEIL_RM_PROGRAM = "/run/current-system/sw/bin/rm";
      };
      fonts =
        pkgs:
        let
          plexRevision = "0b58fb370093f9a9f4ff785d94405710b79de67c";
          plexUrls = name: [
            "https://raw.githubusercontent.com/google/fonts/${plexRevision}/ofl/ibmplexsansjp/${name}"
            "https://cdn.jsdelivr.net/gh/google/fonts@${plexRevision}/ofl/ibmplexsansjp/${name}"
          ];
          plex = pkgs.fetchurl {
            urls = plexUrls "IBMPlexSansJP-Regular.ttf";
            hash = "sha256-Ny+LupXzhoVq5DXcDmnwjbHKwpvtUT2ZFxoK4tMHuio=";
          };
          plexLicense = pkgs.fetchurl {
            urls = plexUrls "OFL.txt";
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
      nixosModules.default = import ./nix/nixos.nix { inherit self; };
      homeManagerModules.default =
        {
          config,
          pkgs,
          lib,
          ...
        }:
        {
          imports = [ ./nix/home-manager.nix ];
          services.keyveil.package = lib.mkDefault (
            let
              packages = self.packages.${pkgs.stdenv.hostPlatform.system};
            in
            if config.targets.genericLinux.enable then packages.linux else packages.default
          );
          services.keyveil.plugins.nh.package =
            lib.mkDefault
              self.packages.${pkgs.stdenv.hostPlatform.system}.keyveil-plugin-nh;
          services.keyveil.plugins.ssh.package = lib.mkDefault (
            pkgs.callPackage ./plugin/ssh/package.nix {
              keyveil = config.services.keyveil.package;
            }
          );
          services.keyveil.plugins.age.package =
            lib.mkDefault
              self.packages.${pkgs.stdenv.hostPlatform.system}.keyveil-plugin-age;
          services.keyveil.plugins.pkcs11.package =
            lib.mkDefault
              self.packages.${pkgs.stdenv.hostPlatform.system}.keyveil-plugin-pkcs11;
        };
      packages = forLinux (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          package = pkgs.callPackage ./nix/package.nix {
            fontPaths = fonts pkgs;
            runtimeLibraryPath = runtimeLibraryPath pkgs;
          };
        in
        {
          default = package.override {
            programs =
              hostPrograms pkgs
              // nixosPrograms
              // {
                # Pin the exact optional presenter without pulling nh into every installation.
                KEYVEIL_NH_PRESENTER = builtins.unsafeDiscardStringContext "${
                  self.packages.${system}.keyveil-plugin-nh
                }/bin/.keyveil-nh-wrapped";
              };
          };
          linux = package.override { programs = hostPrograms pkgs; };
          appimage = pkgs.callPackage ./nix/appimage.nix { fontPaths = fonts pkgs; };
          preview = package.override { preview = true; };
          keyveil-plugin-ssh = pkgs.callPackage ./plugin/ssh/package.nix {
            keyveil = self.packages.${system}.default;
          };
          keyveil-plugin-nh = pkgs.callPackage ./plugin/nh/package.nix {
            fontPaths = fonts pkgs;
            runtimeLibraryPath = runtimeLibraryPath pkgs;
            programs = hostPrograms pkgs // nixosPrograms;
          };
          keyveil-plugin-age = pkgs.callPackage ./plugin/age/package.nix {
            fontPaths = fonts pkgs;
            runtimeLibraryPath = runtimeLibraryPath pkgs;
          };
          keyveil-plugin-pkcs11 = pkgs.callPackage ./plugin/pkcs11/package.nix {
            fontPaths = fonts pkgs;
            runtimeLibraryPath = runtimeLibraryPath pkgs;
          };
        }
      );
      checks = forLinux (system: import ./nix/checks.nix { inherit self system; });
      formatter = forLinux (system: formatter nixpkgs.legacyPackages.${system});
      devShells = forLinux (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          default = pkgs.mkShell {
            env = hostPrograms pkgs;
            KEYVEIL_JOURNAL_REMOTE_PROGRAM = "${pkgs.systemd}/lib/systemd/systemd-journal-remote";
            shellHook = ''
              if [[ -e /run/current-system/nixos-version ]]; then
                ${pkgs.lib.toShellVars nixosPrograms}
                export ${builtins.concatStringsSep " " (builtins.attrNames nixosPrograms)}
              fi
            '';
            inherit (fonts pkgs) KEYVEIL_FONT KEYVEIL_CODE_FONT;
            LD_LIBRARY_PATH = runtimeLibraryPath pkgs + ":" + pkgs.lib.makeLibraryPath [ pkgs.gcr_4 ];
            packages = with pkgs; [
              cargo
              rustc
              rustfmt
              clippy
              (lib.getBin openssh)
              spirv-tools
              # Tools called by the isolated session, unit, keyboard and OpenCode probes.
              (lib.getBin bubblewrap)
              (lib.getBin dbus)
              (lib.getBin systemd)
              (lib.getBin libxkbcommon)
              (lib.getBin util-linux)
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
