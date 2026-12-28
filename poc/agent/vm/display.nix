{
  project ? builtins.getFlake ("git+file://" + toString ../../..),
  probeDir,
}:
let
  inherit (project.inputs) nixpkgs;
  system = "x86_64-linux";
  shell = project.devShells.${system}.default;
  input = builtins.path {
    path = builtins.toPath probeDir;
    name = "keyveil-p18-input";
  };
  machine = nixpkgs.lib.nixosSystem {
    inherit system;
    modules = [
      (import ../../microvm.nix { inherit project; })
      (
        { pkgs, ... }:
        let
          programs = pkgs.runCommand "keyveil-p18-programs" { } ''
            mkdir -p "$out/bin"
            cp ${input}/{microvm,presentation} "$out/bin/"
            chmod 0555 "$out/bin/"*
            ln -s ${pkgs.stdenv.cc.cc.lib}/lib "$out/runtime"
          '';
          probe = "${programs}/bin/microvm";
          config = pkgs.writeText "sway.conf" ''
            xwayland disable
            output * mode 1280x720
            exec ${probe} display-driver
          '';
        in
        {
          networking.hostName = "keyveil-test";
          environment.etc."keyveil-microvm-test".text = "keyveil-test-v1\n";
          users.mutableUsers = false;
          users.allowNoPasswordLogin = true;
          users.users.fixture = {
            isNormalUser = true;
            uid = 1100;
          };
          users.users.kv-ui = {
            isSystemUser = true;
            uid = 1301;
            group = "kv-ui";
          };
          users.groups.kv-ui = { };
          security.sudo.enable = false;
          security.sudo-rs.enable = false;
          systemd.sockets.p18-ui = {
            wantedBy = [ "sockets.target" ];
            listenStreams = [ "/run/p18.sock" ];
            socketConfig = {
              Accept = true;
              SocketUser = "fixture";
              SocketMode = "0600";
            };
          };
          systemd.services."p18-ui@" = {
            environment = {
              inherit (shell) KEYVEIL_FONT KEYVEIL_CODE_FONT LD_LIBRARY_PATH;
              VK_DRIVER_FILES = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json";
              XDG_RUNTIME_DIR = "/run/p18-ui";
            };
            serviceConfig = {
              User = "kv-ui";
              ExecStart = "${probe} display-check";
              RuntimeDirectory = "p18-ui";
              RuntimeDirectoryMode = "0700";
              StandardInput = "socket";
              StandardOutput = "journal+console";
              StandardError = "journal+console";
              NoNewPrivileges = true;
              CapabilityBoundingSet = "";
              ProtectHome = "read-only";
              ProtectSystem = "strict";
              PrivateDevices = true;
              LimitCORE = 0;
              RuntimeMaxSec = 25;
            };
          };
          systemd.services.p18-sway = {
            wantedBy = [ "multi-user.target" ];
            after = [
              "systemd-user-sessions.service"
              "systemd-logind.service"
              "p18-ui.socket"
            ];
            requires = [
              "systemd-logind.service"
              "p18-ui.socket"
            ];
            path = [
              pkgs.acl
              pkgs.sway-unwrapped
            ];
            environment = {
              XDG_RUNTIME_DIR = "/run/user/1100";
              XDG_SESSION_TYPE = "wayland";
              WLR_BACKENDS = "headless";
              WLR_HEADLESS_OUTPUTS = "1";
              WLR_RENDERER = "pixman";
            };
            serviceConfig = {
              User = "fixture";
              PAMName = "login";
              ExecStart = "${pkgs.sway-unwrapped}/bin/sway -c ${config}";
              ExecStopPost = "+${pkgs.systemd}/bin/systemctl --no-block poweroff";
              StandardOutput = "journal+console";
              StandardError = "journal+console";
              RuntimeMaxSec = 35;
            };
          };
        }
      )
    ];
  };
in
machine.config.microvm.declaredRunner
