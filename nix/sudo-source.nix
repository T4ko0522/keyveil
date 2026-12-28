# The display owns the reply pipe. Only its private verifier can inspect
# privileged process metadata. Neither verifier has a display connection.
{
  lib,
  package,
  uid,
  sudoPackage,
  ai,
}:
let
  name = if ai then "keyveil-ai-sudo-source" else "keyveil-sudo-source";
in
{
  socket = {
    wantedBy = [ "sockets.target" ];
    listenStreams = [ "/run/${name}.sock" ];
    socketConfig = {
      Accept = true;
      SocketUser = if ai then "keyveil-sudo" else "keyveil-sudo-input";
      SocketMode = "0600";
      RemoveOnStop = true;
      MaxConnections = 4;
    };
  };
  service = {
    description = "Check the privileged sudo reader of one AskPass pipe";
    unitConfig.CollectMode = "inactive-or-failed";
    serviceConfig = {
      DynamicUser = true;
      User = name;
      ExecStart = "${lib.getExe' package "keyveil-sudo-source"} ${toString uid} ${sudoPackage}/bin/sudo${lib.optionalString ai " ai"}";
      StandardInput = "socket";
      StandardOutput = "null";
      StandardError = "null";
      LimitCORE = 0;
      UMask = "0077";
      NoNewPrivileges = true;
      ProtectSystem = "strict";
      RestrictAddressFamilies = "AF_UNIX";
      PrivateDevices = true;
      ProtectHome = true;
      ProcSubset = "pid";
      RuntimeMaxSec = 3;
      CapabilityBoundingSet = "CAP_SYS_PTRACE CAP_DAC_READ_SEARCH";
      AmbientCapabilities = "CAP_SYS_PTRACE CAP_DAC_READ_SEARCH";
      SystemCallFilter = [
        "@system-service"
        "~ptrace process_vm_readv process_vm_writev pidfd_getfd"
      ];
    };
  };
}
