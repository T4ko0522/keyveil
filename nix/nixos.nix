{ self }:
{
  config,
  lib,
  options,
  pkgs,
  utils,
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
      description = "Explicit system compositor service. Omit both display options to discover a user compositor.";
    };
    waylandSocket = lib.mkOption {
      type = lib.types.str;
      default = "";
      description = "Absolute Wayland socket for an explicit system compositor service.";
    };
  };
  credentials = cfg.credentialBroker;
  protectedCredentials =
    credentials.openpgp.enable
    || credentials.sudo.enable
    || credentials.ssh.enable
    || credentials.git.enable;
  displays =
    lib.optional cfg.sudoBroker.enable cfg.sudoBroker ++ lib.optional protectedCredentials credentials;
  usesUserCompositor = target: target.compositorUnit == "" && target.waylandSocket == "";
  displayServices = import ./user-display.nix {
    inherit lib usesUserCompositor;
    inherit (cfg) package;
    profile = import ./compositor-profile.nix {
      inherit pkgs;
      inherit (cfg) userCompositor;
      inherit (config.programs) niri sway;
      swayPackage = options.programs.sway.package;
    };
  };
in
{
  options.services.keyveil = {
    enable = lib.mkEnableOption "Keyveil system-wide package availability";
    userCompositor = lib.mkOption {
      default = null;
      description = ''
        Compositor for brokers without a system service and socket. By default,
        select the single enabled Niri or Sway desktop. Set this explicitly for
        other desktops, custom Sway packages or multiple enabled compositors.
      '';
      type = lib.types.nullOr (
        lib.types.submodule {
          options = {
            executable = lib.mkOption {
              type = lib.types.pathWith {
                inStore = true;
                absolute = true;
              };
              description = "Nix store path to the running compositor executable behind any launcher.";
            };
            placement = lib.mkOption {
              type = lib.types.enum [
                "session"
                "user-manager"
              ];
              description = ''
                Require the foreground session scope or the user's service manager.
                The latter also requires a single seated login for this user.
              '';
            };
          };
        }
      );
    };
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
      openpgp = {
        enable = lib.mkEnableOption "Keyveil managed GPG agent and Pinentry";
        pcsc.enable = lib.mkEnableOption "PC/SC access for the Keyveil GPG agent (requires pcscd and Polkit)";
        publicKeys = lib.mkOption {
          type = lib.types.listOf (
            (lib.types.addCheck lib.types.path (
              file:
              builtins.isPath file || (lib.types.pathInStore.check file && builtins.hasContext (toString file))
            ))
            // {
              description = "Nix path value or store path with a tracked dependency";
            }
          );
          default = [ ];
          description = ''
            OpenPGP public key files to import into the broker's keyring on agent startup.
            Use Nix path values such as `./signing-public.asc` or paths from derivations so that
            changing a file updates the service. Removing an entry leaves the key in
            the keyring. Never supply private keys to the world-readable Nix store.
          '';
        };
      };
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
        assertions = map (target: {
          assertion = (target.compositorUnit == "") == (target.waylandSocket == "");
          message = "Keyveil display requires both compositorUnit and waylandSocket for a system service, or neither for automatic discovery.";
        }) displays;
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
      (lib.mkIf (lib.any usesUserCompositor displays) displayServices.settings)
      (lib.mkIf (credentials.openpgp.enable && credentials.openpgp.pcsc.enable) {
        assertions = [
          {
            assertion = config.services.pcscd.enable && config.security.polkit.enable;
            message = "services.keyveil.credentialBroker.openpgp.pcsc requires services.pcscd.enable and security.polkit.enable.";
          }
        ];
      })
      (lib.mkIf protectedCredentials (
        import ./credential-broker.nix {
          inherit
            lib
            pkgs
            displayServices
            utils
            ;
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
      ))
      (lib.mkIf cfg.sudoBroker.enable (
        import ./sudo-broker.nix {
          inherit lib displayServices;
          package = cfg.package;
          sudoPackage = config.security.sudo.package;
          inherit (cfg.sudoBroker)
            user
            compositorUnit
            waylandSocket
            ;
          uid = config.users.users.${cfg.sudoBroker.user}.uid or null;
        }
      ))
    ]
  );
}
