{
  project ? builtins.getFlake ("git+file://" + toString ../../..),
  probeDir,
  desktop,
}:
import ./sddm.nix {
  inherit project desktop probeDir;
  modules = [
    (
      {
        pkgs,
        config,
        displayGuest,
        ...
      }:
      let
        # Select the real executable behind the desktop entry. The probes do
        # not know about compositor names, IPC protocols or user unit names.
        profiles = {
          niri = {
            programs.niri = {
              enable = true;
              useNautilus = false;
            };
            executable = "${config.programs.niri.package}/bin/niri";
            placement = "user-manager";
          };
          sway = {
            programs.sway = {
              enable = true;
              extraPackages = [ ];
            };
            executable = "${pkgs.sway-unwrapped.overrideAttrs { isNixOS = true; }}/bin/sway";
            placement = "session";
          };
        };
        profile = profiles.${desktop};
        probe = "${displayGuest.mountPoint}/microvm";
        socket = user: path: {
          wantedBy = [ "sockets.target" ];
          listenStreams = [ path ];
          socketConfig = {
            Accept = true;
            SocketUser = user;
            SocketMode = "0600";
            MaxConnections = 8;
          };
        };
        service = user: args: {
          serviceConfig = {
            User = user;
            ExecStart = "${probe} ${args}";
            StandardInput = "socket";
            StandardOutput = "journal+console";
            StandardError = "journal+console";
            NoNewPrivileges = true;
            CapabilityBoundingSet = "";
            ProtectSystem = "strict";
            ProtectHome = "read-only";
            PrivateDevices = true;
            RestrictNamespaces = true;
            InaccessiblePaths = [
              "-/home"
              "-/root"
            ];
            RestrictAddressFamilies = "AF_UNIX";
            LimitCORE = 0;
            RuntimeMaxSec = 60;
          };
        };
        connector = service "fixture" "wayland-connect";
      in
      {
        inherit (profile) programs;
        environment.etc."keyveil/compositor".source = profile.executable;
        users.groups.p22-ui = { };
        users.users.p22-ui = {
          isSystemUser = true;
          uid = 1301;
          group = "p22-ui";
        };
        systemd.sockets.p22-ui = socket "fixture" "/run/p22-ui.sock";
        systemd.sockets.p22-peer = socket "p22-ui" "/run/p22-peer.sock";
        systemd.services."p22-ui@" = service "p22-ui" "wayland-check ${profile.placement}" // {
          environment = displayGuest.runtime;
        };
        systemd.services."p22-peer@" = connector // {
          serviceConfig = connector.serviceConfig // {
            RuntimeMaxSec = 3;
            SystemCallFilter = [
              "@system-service"
              "~ptrace process_vm_readv process_vm_writev pidfd_getfd"
            ];
          };
        };
        systemd.services.p22-driver = {
          wantedBy = [ "graphical.target" ];
          after = [
            "display-manager.service"
            "p22-ui.socket"
            "p22-peer.socket"
          ];
          environment = displayGuest.runtime // {
            WAYLAND_DISPLAY = "wayland-999";
          };
          serviceConfig = {
            User = "fixture";
            ExecStart = "${probe} wayland-driver";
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
