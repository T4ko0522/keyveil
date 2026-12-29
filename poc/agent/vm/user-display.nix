{
  project ? builtins.getFlake ("git+file://" + toString ../../..),
  probeDir,
  desktop,
}:
import ./sddm.nix {
  inherit project desktop probeDir;
  modules = [
    project.nixosModules.default
    (
      {
        pkgs,
        lib,
        displayGuest,
        ...
      }:
      let
        inherit (displayGuest) mountPoint runtime;
        programs = pkgs.runCommand "keyveil-user-display-programs" { } ''
          mkdir -p "$out/bin"
          for name in keyveil-display-connect microvm keyveil keyveild keyveil-ai-askpass keyveil-sudo-source; do
            ln -s "${mountPoint}/$name" "$out/bin/$name"
          done
          ln -s microvm "$out/bin/keyveil-credential-broker"
          ln -s ${pkgs.stdenv.cc.cc.lib}/lib "$out/runtime"
        '';
        probe = "${programs}/bin/microvm";
      in
      {
        users.users.keyveil-sudo-input.uid = 1301;
        # Run only the fixed, non-mutating guest command through the real AI Sudo path.
        security.sudo-rs.enable = false;
        security.sudo = {
          enable = true;
          extraRules = [
            {
              users = [ "fixture" ];
              runAs = "root";
              commands = [
                {
                  command = "${pkgs.coreutils}/bin/id -u";
                  options = [ "NOPASSWD" ];
                }
              ];
            }
          ];
        };
        programs.niri = lib.mkIf (desktop == "niri") {
          enable = true;
          useNautilus = false;
        };
        programs.sway = lib.mkIf (desktop == "sway") {
          enable = true;
          extraPackages = [ ];
        };
        programs.labwc.enable = desktop == "labwc";
        services.keyveil = {
          enable = true;
          package = programs;
          userCompositor = lib.mkIf (desktop == "labwc") {
            executable = "${pkgs.labwc}/bin/labwc";
            placement = "session";
          };
          sudoBroker = {
            user = "fixture";
            enable = true;
          };
          credentialBroker = {
            user = "fixture";
            sudo.enable = true;
          };
        };
        systemd.services."keyveil-sudo@".environment = runtime;
        # Run a separate probe with the credential broker's arguments and sandbox.
        systemd.services."keyveil-sudo-input@".serviceConfig.StandardError = lib.mkForce "journal+console";
        systemd.services."keyveil-sudo-input@".environment = runtime;
        systemd.services.user-display-driver = {
          wantedBy = [ "graphical.target" ];
          after = [ "display-manager.service" ];
          environment = runtime // {
            XDG_RUNTIME_DIR = "/run/user/1100";
            DBUS_SESSION_BUS_ADDRESS = "unix:path=/run/user/1100/bus";
            KEYVEIL_VM_ID_PROGRAM = "${pkgs.coreutils}/bin/id";
          };
          serviceConfig = {
            User = "fixture";
            ExecStart = "${probe} user-display-driver";
            ExecStopPost = "+${pkgs.systemd}/bin/systemctl --no-block poweroff";
            StandardOutput = "journal+console";
            StandardError = "journal+console";
            RuntimeMaxSec = 75;
          };
        };
      }
    )
  ];
}
