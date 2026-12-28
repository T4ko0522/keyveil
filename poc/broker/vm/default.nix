{
  project ? builtins.getFlake ("git+file://" + toString ../../..),
  probeDir,
}:
let
  inherit (project.inputs) nixpkgs;
  system = "x86_64-linux";
  input = builtins.path {
    path = builtins.toPath (probeDir + "/microvm");
    name = "keyveil-p17-input";
  };
  roles = [
    "user"
    "ui"
    "exec"
    "adapter"
    "session"
  ];
  machine = nixpkgs.lib.nixosSystem {
    inherit system;
    modules = [
      (import ../../microvm.nix { inherit project; })
      (
        { pkgs, lib, ... }:
        let
          programs = pkgs.runCommand "keyveil-p17-programs" { } ''
            mkdir -p "$out/bin" "$out/libexec"
            cp ${input} "$out/bin/probe"
            chmod 0555 "$out/bin/probe"
            ln -s ${pkgs.stdenv.cc.cc.lib}/lib "$out/libexec/runtime"
          '';
          probe = "${programs}/bin/probe";
          protection = {
            NoNewPrivileges = true;
            CapabilityBoundingSet = "";
            AmbientCapabilities = "";
            RestrictAddressFamilies = "AF_UNIX";
            ProtectSystem = "strict";
            ProtectHome = true;
            PrivateDevices = true;
            LimitCORE = 0;
            UMask = "0077";
          };
          user = uid: group: {
            inherit uid group;
            isSystemUser = true;
          };
        in
        {
          networking.hostName = "keyveil-p17";
          microvm.mem = 768;
          microvm.vcpu = 1;
          environment.etc."keyveil-p17".text = "p17-v1\n";
          users.mutableUsers = false;
          users.allowNoPasswordLogin = true;
          users.users = {
            kv-broker = user 1300 "kv-private";
            kv-ui = user 1301 "kv-private";
            kv-exec = user 1302 "kv-private";
            kv-adapter = user 1303 "kv-private";
            kv-session = user 1304 "kv-private";
            kv-user = user 1100 "kv-user";
            kv-driver = user 1400 "kv-driver";
          };
          users.groups = {
            kv-private.gid = 1300;
            kv-user.gid = 1100;
            kv-driver.gid = 1400;
          };
          security.sudo.enable = false;
          security.sudo-rs.enable = false;
          # Only the test driver can request this one guest-local lifecycle event.
          systemd.paths.p17-restart = {
            wantedBy = [ "multi-user.target" ];
            pathConfig.PathExists = "/run/p17-driver/restart";
          };
          systemd.sockets = lib.genAttrs (map (role: "p17-${role}") roles) (name: {
            wantedBy = [ "sockets.target" ];
            listenStreams = [ "/run/${name}.sock" ];
            socketConfig = {
              Accept = true;
              SocketUser = "kv-driver";
              SocketMode = "0600";
              RemoveOnStop = true;
              MaxConnections = 16;
            };
          });
          systemd.services = {
            p17-broker = {
              wantedBy = [ "multi-user.target" ];
              serviceConfig = protection // {
                User = "kv-broker";
                Group = "kv-private";
                ExecStart = "${probe} broker";
                RuntimeDirectory = "keyveil-p17";
                RuntimeDirectoryMode = "0755";
                StandardOutput = "journal+console";
                StandardError = "journal+console";
              };
            };
            p17-restart.serviceConfig = {
              Type = "oneshot";
              RemainAfterExit = true;
              ExecStart = "${pkgs.systemd}/bin/systemctl restart p17-broker.service";
            };
            p17-driver = {
              wantedBy = [ "multi-user.target" ];
              after = [ "p17-broker.service" ] ++ map (role: "p17-${role}.socket") roles;
              wants = [ "p17-broker.service" ];
              requires = map (role: "p17-${role}.socket") roles;
              serviceConfig = protection // {
                Type = "oneshot";
                User = "kv-driver";
                Group = "kv-driver";
                RuntimeDirectory = "p17-driver";
                RuntimeDirectoryMode = "0700";
                ExecStart = "${probe} driver";
                ExecStopPost = "+${pkgs.systemd}/bin/systemctl --no-block poweroff";
                TimeoutStartSec = 60;
                StandardOutput = "journal+console";
                StandardError = "journal+console";
              };
            };
          }
          // lib.listToAttrs (
            map (role: {
              name = "p17-${role}@";
              value.serviceConfig = protection // {
                User = "kv-${role}";
                Group = if role == "user" then "kv-user" else "kv-private";
                ExecStart = "${probe} relay";
                StandardInput = "socket";
                StandardOutput = "socket";
                StandardError = "journal+console";
                RuntimeMaxSec = 60;
              };
            }) roles
          );
        }
      )
    ];
  };
in
machine.config.microvm.declaredRunner
