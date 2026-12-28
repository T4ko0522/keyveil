{
  lib,
  pkgs,
  package,
  user,
  uid,
  compositorUnit,
  waylandSocket,
  openpgp,
  git,
  ssh,
  sudo,
  sudoPackage,
}:
let
  home = "/var/lib/keyveil-gpg";
  roles =
    lib.optional openpgp.enable "keyveil-gpg"
    ++ lib.optional sudo.enable "keyveil-sudo-input"
    ++ lib.optional ssh.enable "keyveil-ssh"
    ++ lib.optional git.enable "keyveil-git";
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
  owner =
    role:
    sandbox
    // {
      User = role;
      Group = role;
      ReadWritePaths = [ "/run/${role}" ] ++ lib.optional (role == "keyveil-gpg") home;
    };
  broker =
    role: mode: dependencies:
    let
      requires = dependencies ++ [ "keyveil-credential-lease.socket" ];
    in
    {
      users.groups.${role} = { };
      users.users.${role} = {
        isSystemUser = true;
        group = role;
      };
      systemd.tmpfiles.rules = [ "d /run/${role} 0700 ${role} ${role} -" ];
      systemd.sockets.${role} = {
        wantedBy = [ "sockets.target" ];
        listenStreams = [ "/run/${role}-${toString uid}.sock" ];
        socketConfig = {
          Accept = true;
          SocketUser = user;
          SocketMode = "0600";
          RemoveOnStop = true;
          MaxConnections =
            if mode == "ssh" then
              16
            else if mode == "git" then
              4
            else
              1;
        };
      };
      systemd.services."${role}@" = {
        description = "Keyveil protected ${mode} operation";
        inherit requires;
        after = requires;
        unitConfig.CollectMode = "inactive-or-failed";
        environment.XDG_RUNTIME_DIR = "/run/${role}";
        serviceConfig = owner role // {
          ExecStart = "${lib.getExe' package "keyveil-credential-broker"} ${mode} ${toString uid} ${compositorUnit} ${waylandSocket}";
          StandardInput = "socket";
          StandardOutput = "null";
          StandardError = "null";
          PrivateDevices = true;
          RuntimeMaxSec = if mode == "ssh" then "infinity" else 130;
          RestrictAddressFamilies =
            if mode == "ssh" || mode == "git" then "AF_UNIX AF_INET AF_INET6 AF_NETLINK" else "AF_UNIX";
        };
      };
    };
in
lib.mkMerge [
  {
    assertions = [
      {
        assertion =
          uid != null
          && uid > 0
          && user != ""
          && user != "root"
          && !(builtins.elem user roles)
          && user != "keyveil-sudo";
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
    users.groups.keyveil-input-clients.members = roles;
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

  }
  (lib.mkIf openpgp.enable (broker "keyveil-gpg" "gpg" [ "keyveil-gpg-agent.service" ]))
  (lib.mkIf openpgp.enable {
    users.users.keyveil-gpg.home = home;
    systemd.tmpfiles.rules = [ "d ${home} 0700 keyveil-gpg keyveil-gpg -" ];
    systemd.sockets.keyveil-gpg-agent = {
      wantedBy = [ "sockets.target" ];
      after = [ "systemd-tmpfiles-setup.service" ];
      listenStreams = [ "${home}/S.gpg-agent" ];
      socketConfig = {
        SocketUser = "keyveil-gpg";
        SocketMode = "0600";
        FileDescriptorName = "std";
        RemoveOnStop = true;
      };
    };
    systemd.services.keyveil-gpg-agent = {
      requires = [ "keyveil-gpg-agent.socket" ];
      after = [ "keyveil-gpg-agent.socket" ];
      serviceConfig = owner "keyveil-gpg" // {
        ExecStart = "${pkgs.gnupg}/bin/gpg-agent --homedir ${home} --options ${settings} --supervised";
        RestrictAddressFamilies = "AF_UNIX AF_NETLINK";
      };
    };
  })
  (lib.mkIf git.enable (broker "keyveil-git" "git" [ ]))
  (lib.mkIf git.enable {
    assertions = [
      {
        assertion =
          git.repositories != [ ]
          && builtins.all (
            url: builtins.match "https://[A-Za-z0-9.-]+(:[0-9]+)?/[A-Za-z0-9._/-]+" url != null
          ) git.repositories;
        message = "services.keyveil.credentialBroker.git requires explicit HTTPS repositories without credentials.";
      }
      {
        assertion = lib.hasPrefix "/" git.caFile;
        message = "services.keyveil.credentialBroker.git.caFile must be an absolute path.";
      }
    ];
    # Each accepted operation keeps its own repository and cache. Cleanup
    # of a preceding instance must not remove the next one's directory.
    systemd.services."keyveil-git@".serviceConfig = {
      RuntimeDirectory = "keyveil-git/%i";
      RuntimeDirectoryMode = "0700";
    };
    environment.etc."keyveil/git.json".text = builtins.toJSON {
      inherit (git) repositories;
      ca_file = git.caFile;
    };
  })
  (lib.mkIf ssh.enable (broker "keyveil-ssh" "ssh" [ "keyveil-ssh-agent.service" ]))
  (lib.mkIf ssh.enable {
    assertions = [
      {
        assertion =
          builtins.all (id: builtins.match "[a-zA-Z0-9_][a-zA-Z0-9._-]*" id != null) ssh.keys
          && builtins.all (dest: dest.identity == null || builtins.elem dest.identity ssh.keys) (
            builtins.attrValues ssh.destinations
          );
        message = "services.keyveil.credentialBroker.ssh requires literal key names and registered identities.";
      }
    ];
    environment.etc."keyveil/ssh.json".text = builtins.toJSON { inherit (ssh) keys destinations; };
    users.users.keyveil-ssh.home = "/var/lib/keyveil-ssh";
    systemd.tmpfiles.rules = [
      "d /var/lib/keyveil-ssh 0700 keyveil-ssh keyveil-ssh -"
      "d /var/lib/keyveil-ssh/keys 0700 keyveil-ssh keyveil-ssh -"
    ];
    systemd.services.keyveil-ssh-agent = {
      after = [ "systemd-tmpfiles-setup.service" ];
      serviceConfig = owner "keyveil-ssh" // {
        ExecStartPre = "${pkgs.coreutils}/bin/rm -f /run/keyveil-ssh/agent.sock";
        ExecStart = "${pkgs.openssh}/bin/ssh-agent -D -a /run/keyveil-ssh/agent.sock";
        StandardOutput = "null";
        StandardError = "null";
      };
    };
  })
  (lib.mkIf sudo.enable (broker "keyveil-sudo-input" "sudo" [ "keyveil-sudo-source.socket" ]))
  (lib.mkIf sudo.enable {
    # Only the metadata check needs access to privileged /proc entries.
    # It cannot read the prompt or the reply and never opens a display.
    systemd.sockets.keyveil-sudo-source = {
      wantedBy = [ "sockets.target" ];
      listenStreams = [ "/run/keyveil-sudo-source.sock" ];
      socketConfig = {
        Accept = true;
        SocketUser = "keyveil-sudo-input";
        SocketMode = "0600";
        RemoveOnStop = true;
        MaxConnections = 4;
      };
    };
    systemd.services."keyveil-sudo-source@" = {
      description = "Check the privileged sudo reader of one AskPass pipe";
      unitConfig.CollectMode = "inactive-or-failed";
      serviceConfig = sandbox // {
        DynamicUser = true;
        User = "keyveil-sudo-source";
        ExecStart = "${lib.getExe' package "keyveil-sudo-source"} ${toString uid} ${sudoPackage}/bin/sudo";
        StandardInput = "socket";
        StandardOutput = "null";
        StandardError = "null";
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
  })
]
