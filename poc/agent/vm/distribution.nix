{
  project ? builtins.getFlake ("git+file://" + toString ../../..),
  probeDir,
}:
let
  inherit (project.inputs) nixpkgs;
  system = "x86_64-linux";
  machine =
    enabled:
    nixpkgs.lib.nixosSystem {
      inherit system;
      modules = [
        (import ../../microvm.nix { inherit project; })
        project.nixosModules.default
        (
          { pkgs, lib, ... }:
          let
            display = {
              user = "fixture";
              compositorUnit = "keyveil-compositor.service";
              waylandSocket = "/run/keyveil-compositor/selected";
            };
            probe = "/run/keyveil-distribution-probe";
          in
          {
            networking.hostName = "keyveil-test";
            system.switch.enable = true;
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
              mem = 3072;
            };
            users.mutableUsers = false;
            users.allowNoPasswordLogin = true;
            users.users.fixture = {
              isNormalUser = true;
              uid = 1100;
            };
            environment.etc."keyveil-microvm-test".text = "keyveil-test-v1\n";
            environment.etc."keyveil-test-target" = lib.mkIf (!enabled) {
              text = "${(machine true).config.system.build.toplevel}\n";
            };

            # Exercise the installed package in both generations. There is
            # deliberately no compositor or session that could accept input.
            services.keyveil = {
              enable = true;
              sudoBroker = display // {
                enable = enabled;
              };
              credentialBroker = display // {
                openpgp.enable = enabled;
                sudo.enable = enabled;
                ssh = {
                  enable = enabled;
                  keys = [ "fixture" ];
                };
                git = {
                  enable = enabled;
                  repositories = [ "https://example.invalid/repo.git" ];
                };
              };
            };

            # The optional AppImage is a Debian binary, loaded only in the guest.
            programs.fuse.enable = true;
            boot.kernelModules = [ "fuse" ];
            systemd.tmpfiles.rules = [
              "L+ /lib64/ld-linux-x86-64.so.2 - - - - ${pkgs.stdenv.cc.bintools.dynamicLinker}"
            ];
            systemd.services.keyveil-distribution-test = {
              wantedBy = [ "multi-user.target" ];
              after = [ "systemd-user-sessions.service" ];
              restartIfChanged = false;
              stopIfChanged = false;
              environment = {
                PATH = lib.mkForce "/run/wrappers/bin:/run/current-system/sw/bin";
                KEYVEIL_TEST_LIBS = lib.makeLibraryPath [
                  pkgs.stdenv.cc.cc.lib
                  pkgs.glibc
                ];
              };
              serviceConfig = {
                ExecStartPre = "${pkgs.coreutils}/bin/install -m0555 /run/keyveil-tests/microvm ${probe}";
                ExecStart = "${probe} distribution";
                ExecStopPost = "${pkgs.systemd}/bin/systemctl --no-block poweroff";
                RuntimeMaxSec = 165;
                StandardOutput = "journal+console";
                StandardError = "journal+console";
                LimitCORE = 0;
              };
            };
          }
        )
      ];
    };
in
(machine false).config.microvm.declaredRunner
