{
  lib,
  pkgs,
  package,
  user,
  uid,
  compositorUnit,
  waylandSocket,
}:
let
  role = "keyveil-gpg";
  home = "/var/lib/${role}";
  settings = pkgs.writeText "keyveil-gpg-agent.conf" ''
    pinentry-program ${lib.getExe' package "keyveil-pinentry"}
    no-allow-loopback-pinentry
    no-allow-external-cache
  '';
  sandbox = {
    LimitCORE = 0;
    UMask = "0077";
    NoNewPrivileges = true;
    CapabilityBoundingSet = "";
    AmbientCapabilities = "";
    ProtectSystem = "strict";
    ProtectHome = "read-only";
    RestrictAddressFamilies = "AF_UNIX";
  };
  owner = sandbox // {
    User = role;
    Group = role;
    ReadWritePaths = [
      home
      "/run/${role}"
    ];
  };
in
{
  assertions = [
    {
      assertion =
        uid != null && uid > 0 && user != "" && user != "root" && user != role && user != "keyveil-sudo";
      message = "services.keyveil.credentialBroker requires a distinct non-root desktop user with a static UID.";
    }
    {
      assertion = builtins.match "[a-zA-Z0-9_.@:-]+[.]service" compositorUnit != null;
      message = "services.keyveil.credentialBroker.compositorUnit must name a system service.";
    }
    {
      assertion =
        lib.hasPrefix "/" waylandSocket
        && builtins.match "[/a-zA-Z0-9_.+-]+" waylandSocket != null
        && !(builtins.elem ".." (lib.splitString "/" waylandSocket));
      message = "services.keyveil.credentialBroker.waylandSocket must be an absolute socket path without expansions.";
    }
  ];
  users.groups.${role} = { };
  users.users.${role} = {
    isSystemUser = true;
    group = role;
    inherit home;
  };
  users.groups.keyveil-input-clients.members = [ role ];
  systemd.tmpfiles.rules = [
    "d ${home} 0700 ${role} ${role} -"
    "d /run/${role} 0700 ${role} ${role} -"
  ];

  # Only display leases cross this proxy. The desktop daemon never gets
  # a descriptor for the agent, a private dialog or a response pipe.
  systemd.sockets.keyveil-credential-lease = {
    wantedBy = [ "sockets.target" ];
    listenStreams = [ "/run/keyveil-credential-lease.sock" ];
    socketConfig = {
      SocketGroup = "keyveil-input-clients";
      SocketMode = "0660";
      RemoveOnStop = true;
    };
  };
  systemd.services.keyveil-credential-lease.serviceConfig = sandbox // {
    User = user;
    ExecStart = "${pkgs.systemd}/lib/systemd/systemd-socket-proxyd /run/user/${toString uid}/keyveil/daemon.sock";
    PrivateDevices = true;
  };

  systemd.sockets.keyveil-gpg-agent = {
    wantedBy = [ "sockets.target" ];
    after = [ "systemd-tmpfiles-setup.service" ];
    listenStreams = [ "${home}/S.gpg-agent" ];
    socketConfig = {
      SocketUser = role;
      SocketMode = "0600";
      FileDescriptorName = "std";
      RemoveOnStop = true;
    };
  };
  systemd.services.keyveil-gpg-agent = {
    requires = [ "keyveil-gpg-agent.socket" ];
    after = [ "keyveil-gpg-agent.socket" ];
    serviceConfig = owner // {
      ExecStart = "${pkgs.gnupg}/bin/gpg-agent --homedir ${home} --options ${settings} --supervised";
      RestrictAddressFamilies = "AF_UNIX AF_NETLINK";
    };
  };
  systemd.sockets.keyveil-gpg = {
    wantedBy = [ "sockets.target" ];
    listenStreams = [ "/run/keyveil-gpg-${toString uid}.sock" ];
    socketConfig = {
      Accept = true;
      SocketUser = user;
      SocketMode = "0600";
      RemoveOnStop = true;
      MaxConnections = 1;
    };
  };
  systemd.services."keyveil-gpg@" = {
    description = "Keyveil protected OpenPGP operation";
    requires = [
      "keyveil-gpg-agent.service"
      "keyveil-credential-lease.socket"
    ];
    after = [
      "keyveil-gpg-agent.service"
      "keyveil-credential-lease.socket"
    ];
    unitConfig.CollectMode = "inactive-or-failed";
    environment.XDG_RUNTIME_DIR = "/run/${role}";
    serviceConfig = owner // {
      ExecStart = "${lib.getExe' package "keyveil-credential-broker"} gpg ${toString uid} ${compositorUnit} ${waylandSocket}";
      StandardInput = "socket";
      StandardOutput = "null";
      StandardError = "null";
      PrivateDevices = true;
      RuntimeMaxSec = 130;
    };
  };
}
