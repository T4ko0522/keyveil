{
  lib,
  package,
  user,
  uid,
  compositorUnit,
  waylandSocket,
}:
{
  assertions = [
    {
      assertion = uid != null && uid > 0;
      message = "services.keyveil.sudoBroker requires a non-root user with a static UID.";
    }
    {
      assertion = builtins.match "[a-zA-Z0-9_.@:-]+[.]service" compositorUnit != null;
      message = "services.keyveil.sudoBroker.compositorUnit must name a system service.";
    }
    {
      assertion =
        lib.hasPrefix "/" waylandSocket
        && builtins.match "[/a-zA-Z0-9_.+-]+" waylandSocket != null
        && !(builtins.elem ".." (lib.splitString "/" waylandSocket));
      message = "services.keyveil.sudoBroker.waylandSocket must be an absolute socket path without expansions.";
    }
    {
      assertion = user != "" && user != "root" && user != "keyveil-sudo";
      message = "services.keyveil.sudoBroker.user must select a desktop user distinct from the broker.";
    }
  ];
  users.users.keyveil-sudo = {
    isSystemUser = true;
    group = "keyveil-sudo";
  };
  users.groups.keyveil-sudo = { };
  systemd.sockets.keyveil-sudo = {
    wantedBy = [ "sockets.target" ];
    listenStreams = [ "/run/keyveil-sudo-${toString uid}.sock" ];
    socketConfig = {
      Accept = true;
      SocketUser = user;
      SocketMode = "0600";
      RemoveOnStop = true;
      MaxConnections = 1;
    };
  };
  systemd.services."keyveil-sudo@" = {
    description = "Keyveil protected sudo display";
    unitConfig.CollectMode = "inactive-or-failed";
    environment.XDG_RUNTIME_DIR = "/run/keyveil-sudo";
    serviceConfig = {
      User = "keyveil-sudo";
      Group = "keyveil-sudo";
      ExecStart = "${lib.getExe' package "keyveil"} sudo-broker ${toString uid} ${compositorUnit} ${waylandSocket}";
      StandardInput = "socket";
      StandardOutput = "null";
      StandardError = "journal";
      RuntimeDirectory = "keyveil-sudo";
      RuntimeDirectoryMode = "0700";
      RuntimeMaxSec = 130;
      LimitCORE = 0;
      UMask = "0077";
      NoNewPrivileges = true;
      CapabilityBoundingSet = "";
      AmbientCapabilities = "";
      ProtectSystem = "strict";
      ProtectHome = "read-only";
      PrivateDevices = true;
      RestrictAddressFamilies = "AF_UNIX";
    };
  };
}
