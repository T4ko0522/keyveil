{
  lib,
  package,
  usesUserCompositor,
  profile,
}:
let
  missingProfile = "Keyveil display discovery requires one supported desktop or an explicit services.keyveil.userCompositor. For a system service, set compositorUnit and waylandSocket together.";
in
{
  settings = {
    assertions = [
      {
        assertion = profile != null;
        message = missingProfile;
      }
    ];
    environment.etc = lib.mkIf (profile != null) {
      "keyveil/compositor.json".text = builtins.toJSON {
        # Serializing a Nix path directly would copy the file into the store.
        executable = toString profile.executable;
        inherit (profile) placement;
        trust.read-only-under = builtins.storeDir;
      };
    };
  };

  forBroker =
    target@{
      uid,
      user,
      compositorUnit,
      waylandSocket,
    }:
    role:
    let
      enabled = usesUserCompositor target;
      connector = "${role}-display";
      endpoint = "/run/${connector}.sock";
      connectorConfig = lib.mkIf enabled {
        systemd.services."${role}@" = {
          requires = [ "${connector}.socket" ];
          after = [ "${connector}.socket" ];
        };
        systemd.sockets.${connector} = {
          wantedBy = [ "sockets.target" ];
          listenStreams = [ endpoint ];
          socketConfig = {
            Accept = true;
            SocketUser = role;
            SocketMode = "0600";
            RemoveOnStop = true;
            MaxConnections = 16;
          };
        };
        systemd.services."${connector}@" = {
          description = "Connect ${role} to a pinned user compositor";
          unitConfig.CollectMode = "inactive-or-failed";
          serviceConfig = {
            User = user;
            ExecStart = "${lib.getExe' package "keyveil-display-connect"} ${toString uid}";
            StandardInput = "socket";
            StandardOutput = "null";
            StandardError = "null";
            RuntimeMaxSec = 3;
            LimitCORE = 0;
            UMask = "0077";
            NoNewPrivileges = true;
            CapabilityBoundingSet = "";
            AmbientCapabilities = "";
            ProtectSystem = "strict";
            ProtectHome = "read-only";
            InaccessiblePaths = [
              "-/home"
              "-/root"
            ];
            ProcSubset = "pid";
            PrivateDevices = true;
            RestrictAddressFamilies = "AF_UNIX";
            RestrictNamespaces = true;
            SystemCallFilter = [
              "@system-service"
              "~ptrace process_vm_readv process_vm_writev pidfd_getfd"
            ];
          };
        };
      };
    in
    {
      # ExecStart may be evaluated before the NixOS assertions.
      arguments =
        if !enabled then
          "${compositorUnit} ${waylandSocket}"
        else if profile == null then
          throw missingProfile
        else
          "user/${profile.placement} ${endpoint}";
      withConnector =
        broker:
        lib.mkMerge [
          broker
          connectorConfig
        ];
    };
}
