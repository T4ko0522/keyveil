{ self }:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.keyveil;
  display = {
    user = lib.mkOption {
      type = lib.types.str;
      default = "";
      description = "Desktop user with a statically assigned UID for protected operations.";
    };
    compositorUnit = lib.mkOption {
      type = lib.types.str;
      default = "";
      description = "Trusted system service whose MainPID owns the user's Wayland compositor.";
    };
    waylandSocket = lib.mkOption {
      type = lib.types.str;
      default = "";
      description = "Absolute Wayland socket path accessible to the selected service accounts.";
    };
  };
  credentials = cfg.credentialBroker;
in
{
  options.services.keyveil = {
    enable = lib.mkEnableOption "Keyveil system-wide package availability";
    credentialBroker = display // {
      git = {
        enable = lib.mkEnableOption "Keyveil managed Git HTTPS transport";
        repositories = lib.mkOption {
          description = "Exact HTTPS repository URLs without credentials, queries or redirects.";
          type = lib.types.listOf lib.types.str;
          default = [ ];
        };
        caFile = lib.mkOption {
          description = "Root-managed TLS CA bundle for Git HTTPS.";
          type = lib.types.str;
          default = "/etc/ssl/certs/ca-certificates.crt";
        };
      };
      ssh = {
        enable = lib.mkEnableOption "Keyveil managed OpenSSH client and agent";
        keys = lib.mkOption {
          description = "Registered key names in the protected SSH keys directory.";
          type = lib.types.listOf lib.types.str;
          default = [ ];
        };
        destinations = lib.mkOption {
          description = "Login aliases with fixed hosts, ports and usernames.";
          default = { };
          type = lib.types.attrsOf (
            lib.types.submodule {
              options = {
                host = lib.mkOption { type = lib.types.str; };
                user = lib.mkOption { type = lib.types.str; };
                port = lib.mkOption {
                  type = lib.types.port;
                  default = 22;
                };
                identity = lib.mkOption {
                  type = lib.types.nullOr lib.types.str;
                  default = null;
                };
              };
            }
          );
        };
      };
      sudo.enable = lib.mkEnableOption "Keyveil protected sudo AskPass";
      openpgp.enable = lib.mkEnableOption "Keyveil managed GPG agent and Pinentry";
    };
    sudoBroker = display // {
      enable = lib.mkEnableOption "Keyveil protected AI sudo display";
    };
    systemdPasswordAgent.users = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "Trusted users allowed to answer or cancel any system-wide systemd password request.";
    };
    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "inputs.keyveil.packages.\${pkgs.stdenv.hostPlatform.system}.default";
      description = "Keyveil package for system services. Configure the matching desktop clients with Home Manager.";
    };
  };
  config = lib.mkIf cfg.enable (
    lib.mkMerge [
      {
        environment.systemPackages = [ cfg.package ];
        users.groups.keyveil-password = lib.mkIf (cfg.systemdPasswordAgent.users != [ ]) {
          members = cfg.systemdPasswordAgent.users;
        };
        systemd.sockets.keyveil-systemd-agent = lib.mkIf (cfg.systemdPasswordAgent.users != [ ]) {
          wantedBy = [ "sockets.target" ];
          listenStreams = [ "/run/keyveil-systemd-agent.sock" ];
          socketConfig = {
            Accept = true;
            SocketGroup = "keyveil-password";
            SocketMode = "0660";
            RemoveOnStop = true;
            MaxConnections = 8;
          };
        };
        systemd.services."keyveil-systemd-agent@" = lib.mkIf (cfg.systemdPasswordAgent.users != [ ]) {
          description = "Keyveil reply to one systemd password request";
          unitConfig.CollectMode = "inactive-or-failed";
          serviceConfig = {
            ExecStart = "${lib.getExe' cfg.package "keyveil-systemd-agent"} --reply";
            StandardInput = "socket";
            StandardOutput = "null";
            StandardError = "journal";
            RuntimeMaxSec = 130;
            LimitCORE = 0;
            NoNewPrivileges = true;
            CapabilityBoundingSet = "";
            ProtectSystem = "strict";
            ProtectHome = true;
            PrivateDevices = true;
            RestrictAddressFamilies = "AF_UNIX";
          };
        };
      }
      (lib.mkIf
        (
          credentials.openpgp.enable
          || credentials.sudo.enable
          || credentials.ssh.enable
          || credentials.git.enable
        )
        (
          import ./credential-broker.nix {
            inherit lib pkgs;
            package = cfg.package;
            inherit (credentials)
              user
              compositorUnit
              waylandSocket
              git
              openpgp
              ssh
              sudo
              ;
            sudoPackage = config.security.sudo.package;
            uid = config.users.users.${credentials.user}.uid or null;
          }
        )
      )
      (lib.mkIf cfg.sudoBroker.enable (
        import ./sudo-broker.nix {
          inherit lib;
          package = cfg.package;
          sudoPackage = config.security.sudo.package;
          inherit (cfg.sudoBroker) user compositorUnit waylandSocket;
          uid = config.users.users.${cfg.sudoBroker.user}.uid or null;
        }
      ))
    ]
  );
}
