{
  project ? builtins.getFlake ("git+file://" + toString ../../..),
  probeDir,
}:
let
  inherit (project.inputs) nixpkgs;
  system = "x86_64-linux";
  shell = project.devShells.${system}.default;
  machine = nixpkgs.lib.nixosSystem {
    inherit system;
    modules = [
      (import ../../microvm.nix { inherit project; })
      ./compositor.nix
      (import ../../../nix/nixos.nix { self = project; })
      (
        { pkgs, lib, ... }:
        let
          display = {
            inherit (shell) KEYVEIL_FONT KEYVEIL_CODE_FONT;
            LD_LIBRARY_PATH = shell.LD_LIBRARY_PATH + ":" + lib.makeLibraryPath [ pkgs.stdenv.cc.cc.lib ];
            VK_DRIVER_FILES = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json";
          };
          root = "/opt/keyveil-programs/bin";
          probe = "${root}/microvm";
          names = [
            "keyveil"
            "keyveild"
            "keyveil-gpg"
            "keyveil-pinentry"
            "keyveil-credential-broker"
          ];
          sources = map (n: "/run/keyveil-tests/${n}") ([ "microvm" ] ++ names);
          package = pkgs.linkFarm "keyveil-guest-programs" (
            map (n: {
              name = "bin/${n}";
              path = "${root}/${n}";
            }) names
          );
          logs = {
            StandardOutput = "journal+console";
            StandardError = "journal+console";
            LimitCORE = 0;
          };
        in
        {
          networking.hostName = "keyveil-test";
          environment.etc."keyveil-microvm-test".text = "keyveil-test-v1\n";
          microvm = {
            shares = [
              {
                tag = "probe";
                source = probeDir;
                mountPoint = "/run/keyveil-tests";
                readOnly = true;
                proto = "9p";
              }
            ];
          };
          users.mutableUsers = false;
          users.allowNoPasswordLogin = true;
          users.users.fixture = {
            isNormalUser = true;
            uid = 1100;
          };
          users.users.keyveil-gpg.uid = 1302;
          environment.systemPackages = [
            pkgs.grim
            pkgs.libxkbcommon
            pkgs.gnupg
            pkgs.gitMinimal
          ];
          services.keyveil = {
            enable = true;
            inherit package;
            credentialBroker = {
              user = "fixture";
              compositorUnit = "keyveil-compositor.service";
              waylandSocket = "/run/keyveil-compositor/selected";
              openpgp.enable = true;
            };
          };
          systemd.tmpfiles.rules = [
            "d ${root} 0755 root root -"
            "d /run/keyveil-sample 0755 keyveil-gpg keyveil-gpg -"
          ];
          systemd.services."keyveil-gpg@".environment = display;
          systemd.services.keyveil-gpg-agent.environment = display;
          systemd.services.keyveil-managed-seed = {
            after = [ "keyveil-gpg-agent.socket" ];
            requires = [ "keyveil-gpg-agent.socket" ];
            serviceConfig = logs // {
              Type = "oneshot";
              User = "keyveil-gpg";
              RuntimeDirectory = "keyveil-origin-test";
              RuntimeDirectoryMode = "0700";
              UMask = "0077";
              ExecStartPre = "+${pkgs.coreutils}/bin/install -m0555 -t ${root} ${lib.concatStringsSep " " sources}";
              ExecStart = "${probe} seed";
              TimeoutStartSec = 70;
            };
          };
          systemd.services.keyveil-managed-test = {
            wantedBy = [ "multi-user.target" ];
            wants = [ "keyveil-managed-seed.service" ];
            requires = [ "keyveil-compositor.service" ];
            after = [
              "keyveil-managed-seed.service"
              "keyveil-compositor.service"
              "systemd-user-sessions.service"
            ];
            environment = display // {
              XDG_RUNTIME_DIR = "/run/user/1100";
              XDG_SESSION_TYPE = "wayland";
              DBUS_SESSION_BUS_ADDRESS = "unix:path=/run/user/1100/bus";
              PATH = lib.mkForce "/run/wrappers/bin:/run/current-system/sw/bin";
            };
            serviceConfig = logs // {
              User = "fixture";
              PAMName = "login";
              ExecStart = "${probe} managed";
              ExecStopPost = "+${pkgs.systemd}/bin/systemctl --no-block poweroff";
              RuntimeMaxSec = 120;
            };
          };
        }
      )
    ];
  };
in
machine.config.microvm.declaredRunner
