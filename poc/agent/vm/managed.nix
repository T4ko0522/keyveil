{
  project ? builtins.getFlake ("git+file://" + toString ../../..),
  probeDir,
  suite ? "openpgp",
  packaged ? false,
}:
let
  inherit (project.inputs) nixpkgs;
  system = "x86_64-linux";
  shell = project.devShells.${system}.default;
  git = suite == "git";
  gpg = suite == "openpgp";
  sudo = suite == "sudo";
  ssh = suite == "ssh";
  machine = nixpkgs.lib.nixosSystem {
    inherit system;
    modules = [
      (import ../../microvm.nix { inherit project; })
      ./compositor.nix
      (import ../../../nix/nixos.nix { self = project; })
      (
        { pkgs, lib, ... }:
        let
          display = {
            inherit (shell) KEYVEIL_FONT KEYVEIL_CODE_FONT;
            LD_LIBRARY_PATH = shell.LD_LIBRARY_PATH + ":" + lib.makeLibraryPath [ pkgs.stdenv.cc.cc.lib ];
            VK_DRIVER_FILES = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json";
          };
          brokerDisplay = if packaged then { inherit (display) VK_DRIVER_FILES; } else display;
          root = "/opt/keyveil-programs/bin";
          probe = "${root}/microvm";
          pcscProbe = pkgs.runCommandCC "keyveil-pcsc-probe" { nativeBuildInputs = [ pkgs.rustc ]; } ''
            rustc --edition 2024 ${./pcsc.rs} -L native=${lib.getLib pkgs.pcsclite}/lib -o "$out"
          '';
          names = [
            "keyveil"
            "keyveild"
            "keyveil-credential-broker"
          ]
          ++ lib.optionals git [
            "git-remote-keyveil"
            "keyveil-git-askpass"
            "keyveil-git-publish"
          ]
          ++ lib.optionals gpg [
            "keyveil-gpg"
            "keyveil-pinentry"
          ]
          ++ lib.optionals ssh [
            "keyveil-ssh"
            "keyveil-ssh-askpass"
            "keyveil-ssh-add"
            "keyveil-ssh-keygen"
          ]
          ++ lib.optionals sudo [
            "keyveil-sudo-askpass"
            "keyveil-sudo-source"
          ];
          sources = map (n: "/run/keyveil-tests/${n}") ([ "microvm" ] ++ lib.optionals (!packaged) names);
          package =
            if packaged then
              project.packages.${system}.default
            else
              pkgs.linkFarm "keyveil-guest-programs" (
                map (n: {
                  name = "bin/${n}";
                  path = "${root}/${n}";
                }) names
              );
          logs = {
            StandardOutput = "journal+console";
            StandardError = "journal+console";
            LimitCORE = 0;
          };
        in
        {
          imports = lib.optional git ./git.nix;
          networking.hostName = "keyveil-test";
          environment.etc."keyveil-microvm-test".text = "keyveil-test-v1\n";
          microvm = {
            mem = lib.mkIf (ssh || git) 3072;
            shares = [
              {
                tag = "probe";
                source = probeDir;
                mountPoint = "/run/keyveil-tests";
                readOnly = true;
                proto = "9p";
              }
            ];
          };
          users.mutableUsers = false;
          users.allowNoPasswordLogin = true;
          users.users.fixture = {
            isNormalUser = true;
            uid = 1100;
          };
          users.users.keyveil-ssh = lib.mkIf ssh { uid = 1303; };
          users.users.keyveil-gpg = lib.mkIf gpg { uid = 1302; };
          services.pcscd.enable = lib.mkIf gpg true;
          security.polkit.enable = lib.mkIf gpg true;
          environment.systemPackages = [
            pkgs.grim
            pkgs.libxkbcommon
          ]
          ++ lib.optionals ssh [
            pkgs.openssh
            pkgs.gitMinimal
          ]
          ++ lib.optionals gpg [
            pkgs.gnupg
            pkgs.gitMinimal
          ];
          services.keyveil = {
            enable = true;
            inherit package;
            credentialBroker = {
              user = "fixture";
              compositorUnit = "keyveil-compositor.service";
              waylandSocket = "/run/keyveil-compositor/selected";
              openpgp.enable = gpg;
              openpgp.pcsc.enable = gpg;
              sudo.enable = sudo;
              ssh = lib.mkIf ssh {
                enable = true;
                keys = [ "main" ];
                destinations.untrusted = {
                  host = "localhost";
                  user = "fixture";
                  port = 2222;
                  identity = "main";
                };
                destinations.loop = {
                  host = "127.0.0.1";
                  user = "fixture";
                  port = 2222;
                  identity = "main";
                };
              };
            };
          };
          services.openssh = lib.mkIf ssh {
            enable = true;
            openFirewall = false;
            ports = [ 2222 ];
            listenAddresses = [
              {
                addr = "127.0.0.1";
                port = 2222;
              }
            ];
            hostKeys = [
              {
                path = "/etc/ssh/ssh_host_ed25519_key";
                type = "ed25519";
              }
            ];
            authorizedKeysFiles = lib.mkForce [ "/run/keyveil-public/%u" ];
            settings = {
              PasswordAuthentication = false;
              KbdInteractiveAuthentication = false;
              PermitRootLogin = "no";
              ForceCommand = "${probe} ssh-payload";
              DisableForwarding = true;
            };
          };
          systemd.services."keyveil-ssh@" = lib.mkIf ssh { environment = brokerDisplay; };
          systemd.services.keyveil-managed-ssh = lib.mkIf ssh {
            after = [
              "keyveil-managed-install.service"
              "sshd.service"
            ];
            requires = [
              "keyveil-managed-install.service"
              "sshd.service"
            ];
            serviceConfig = logs // {
              Type = "oneshot";
              User = "keyveil-ssh";
              ExecStart = "${probe} seed-ssh";
              ExecStartPost = "+${pkgs.coreutils}/bin/install -D -m0644 /var/lib/keyveil-ssh/keys/main.pub /run/keyveil-public/fixture";
            };
          };
          security.sudo-rs.enable = lib.mkIf sudo false;
          security.sudo = lib.mkIf sudo {
            enable = true;
            extraConfig = ''
              Defaults passwd_tries=1
              Defaults timestamp_type=ppid
            '';
            extraRules = [
              {
                users = [ "fixture" ];
                runAs = "root";
                commands = [ "${probe} sudo-payload" ];
              }
            ];
          };
          security.pam.services.sudo.rules.auth.keyveil-probe = lib.mkIf sudo {
            order = 1;
            control = "[success=done default=die]";
            modulePath = "${pkgs.pam}/lib/security/pam_exec.so";
            args = [
              "quiet"
              "expose_authtok"
              "seteuid"
              probe
              "pam"
            ];
          };
          systemd.tmpfiles.rules = [
            "d ${root} 0755 root root -"
          ]
          ++ lib.optional gpg "d /run/keyveil-sample 0755 keyveil-gpg keyveil-gpg -";
          systemd.services."keyveil-git@" = lib.mkIf git { environment = brokerDisplay; };
          systemd.services."keyveil-sudo-input@" = lib.mkIf sudo { environment = brokerDisplay; };
          systemd.services."keyveil-gpg@" = lib.mkIf gpg { environment = brokerDisplay; };
          systemd.services.keyveil-gpg-agent = lib.mkIf gpg {
            environment = brokerDisplay;
            serviceConfig = {
              StandardOutput = "journal+console";
              ExecStartPost = [ "${pcscProbe} agent" ];
            };
          };
          systemd.services.keyveil-managed-install.serviceConfig = {
            Type = "oneshot";
            RemainAfterExit = true;
            ExecStart = "${pkgs.coreutils}/bin/install -m0555 -t ${root} ${lib.concatStringsSep " " sources}";
          };
          systemd.services.keyveil-managed-seed = lib.mkIf gpg {
            after = [
              "keyveil-gpg-agent.service"
              "keyveil-managed-install.service"
            ];
            requires = [
              "keyveil-gpg-agent.service"
              "keyveil-managed-install.service"
            ];
            serviceConfig = logs // {
              Type = "oneshot";
              User = "keyveil-gpg";
              RuntimeDirectory = "keyveil-origin-test";
              RuntimeDirectoryMode = "0700";
              UMask = "0077";
              ExecStart = "${probe} seed";
              ExecStartPost = [ "${pcscProbe} other" ];
              TimeoutStartSec = 70;
            };
          };
          systemd.services.keyveil-managed-test = {
            wantedBy = [ "multi-user.target" ];
            wants = [
              "keyveil-managed-install.service"
            ]
            ++ lib.optional gpg "keyveil-managed-seed.service"
            ++ lib.optional ssh "keyveil-managed-ssh.service"
            ++ lib.optional git "keyveil-managed-https.service";
            requires = [ "keyveil-compositor.service" ];
            after = [
              "keyveil-managed-install.service"
              "keyveil-managed-seed.service"
              "keyveil-managed-ssh.service"
              "keyveil-managed-https.service"
              "keyveil-compositor.service"
              "systemd-user-sessions.service"
            ];
            environment = display // {
              XDG_RUNTIME_DIR = "/run/user/1100";
              XDG_SESSION_TYPE = "wayland";
              DBUS_SESSION_BUS_ADDRESS = "unix:path=/run/user/1100/bus";
              PATH = lib.mkForce "/run/wrappers/bin:/run/current-system/sw/bin";
            };
            serviceConfig = logs // {
              User = "fixture";
              PAMName = "login";
              ExecStart = "${probe} managed ${suite}";
              ExecStopPost = "+${pkgs.systemd}/bin/systemctl --no-block poweroff";
              RuntimeMaxSec = if git then 185 else 120;
            };
          };
        }
      )
    ];
  };
in
machine.config.microvm.declaredRunner
