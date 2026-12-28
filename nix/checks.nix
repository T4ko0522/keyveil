{ self, system }:
let
  inherit (self.inputs) nixpkgs home-manager;
  pkgs = nixpkgs.legacyPackages.${system};
  packages = self.packages.${system};
  home =
    (home-manager.lib.homeManagerConfiguration {
      inherit pkgs;
      modules = [
        self.homeManagerModules.default
        {
          home.username = "keyveil";
          home.homeDirectory = "/home/keyveil";
          home.stateVersion = "26.05";
          services.keyveil.enable = true;
        }
      ];
    }).config;
  os =
    (nixpkgs.lib.nixosSystem {
      inherit system;
      modules = [
        self.nixosModules.default
        {
          system.stateVersion = "26.05";
          services.keyveil.enable = true;
          users.users.fixture = {
            isNormalUser = true;
            uid = 1100;
          };
          services.keyveil.sudoBroker = {
            enable = true;
            user = "fixture";
            compositorUnit = "keyveil-compositor.service";
            waylandSocket = "/run/keyveil-compositor/selected";
          };
          services.keyveil.credentialBroker = {
            user = "fixture";
            compositorUnit = "keyveil-compositor.service";
            waylandSocket = "/run/keyveil-compositor/selected";
            openpgp.enable = true;
            git = {
              enable = true;
              repositories = [ "https://example.invalid/test.git" ];
            };
            sudo.enable = true;
            ssh = {
              enable = true;
              keys = [ "main" ];
              destinations.work = {
                host = "example.invalid";
                user = "fixture";
                identity = "main";
              };
            };
          };
        }
      ];
    }).config;
  # Pass only evaluation results to the sandbox, without building a user profile or OS.
  moduleCheck =
    name: values:
    pkgs.runCommandCC "keyveil-${name}"
      (builtins.mapAttrs (_: builtins.toJSON) values // { nativeBuildInputs = [ pkgs.rustc ]; })
      ''
        rustc --edition 2024 --test --cfg ${name} ${./modules.rs} -o check
        ./check
        touch "$out"
      '';
in
{
  inherit (packages)
    default
    linux
    preview
    appimage
    keyveil-plugin-nh
    keyveil-plugin-ssh
    keyveil-plugin-age
    keyveil-plugin-pkcs11
    ;
  home-manager = moduleCheck "home_manager" {
    PACKAGE = builtins.elem packages.default home.home.packages;
    UNIT =
      toString home.xdg.configFile."systemd/user/keyveild.service".source
      == "${packages.default}/lib/systemd/user/keyveild.service";
    AUTOSTART =
      toString home.xdg.configFile."systemd/user/graphical-session.target.wants/keyveild.service".source
      == "${packages.default}/lib/systemd/user/keyveild.service";
    ASSERTIONS = builtins.all (a: a.assertion) home.assertions;
  };
  nixos = moduleCheck "nixos" {
    PACKAGE = builtins.elem packages.default os.environment.systemPackages;
    SYSTEM_SERVICE = os.systemd.services ? keyveild;
    USER_SERVICE = os.systemd.user.services ? keyveild;
    GIT =
      os.systemd.services."keyveil-git@".serviceConfig.User == "keyveil-git"
      && os.systemd.sockets.keyveil-git.socketConfig.SocketUser == "fixture"
      && os.systemd.sockets.keyveil-git.socketConfig.SocketMode == "0600"
      &&
        (builtins.fromJSON os.environment.etc."keyveil/git.json".text).repositories
        == [ "https://example.invalid/test.git" ];
    SSH =
      os.systemd.services."keyveil-ssh@".serviceConfig.User == "keyveil-ssh"
      && os.systemd.services.keyveil-ssh-agent.serviceConfig.User == "keyveil-ssh"
      && os.systemd.sockets.keyveil-ssh.socketConfig.SocketUser == "fixture"
      && os.systemd.sockets.keyveil-ssh.socketConfig.SocketMode == "0600"
      && (builtins.fromJSON os.environment.etc."keyveil/ssh.json".text).destinations.work.port == 22;
    AI_SUDO =
      os.systemd.services."keyveil-sudo@".serviceConfig.User == "keyveil-sudo"
      && os.systemd.services."keyveil-sudo@".serviceConfig.CapabilityBoundingSet == ""
      && os.systemd.sockets.keyveil-sudo.listenStreams == [ "/run/keyveil-sudo-1100.sock" ]
      && os.systemd.sockets.keyveil-sudo.socketConfig.SocketUser == "fixture"
      && os.systemd.sockets.keyveil-sudo.socketConfig.SocketMode == "0600"
      && os.systemd.sockets.keyveil-ai-sudo-source.socketConfig.SocketUser == "keyveil-sudo"
      && os.systemd.sockets.keyveil-ai-sudo-source.socketConfig.SocketMode == "0600"
      && os.systemd.services."keyveil-ai-sudo-source@".serviceConfig.DynamicUser
      &&
        os.systemd.services."keyveil-ai-sudo-source@".serviceConfig.ExecStart
        == "${packages.default}/bin/keyveil-sudo-source 1100 ${os.security.sudo.package}/bin/sudo ai";
    SUDO_INPUT =
      os.systemd.services."keyveil-sudo-input@".serviceConfig.CapabilityBoundingSet == ""
      && os.systemd.sockets.keyveil-sudo-source.socketConfig.SocketUser == "keyveil-sudo-input"
      && os.systemd.sockets.keyveil-sudo-source.socketConfig.SocketMode == "0600";
    GPG =
      os.systemd.services."keyveil-gpg@".serviceConfig.User == "keyveil-gpg"
      && os.systemd.sockets.keyveil-gpg.socketConfig.SocketUser == "fixture"
      && os.systemd.sockets.keyveil-gpg.socketConfig.MaxConnections == 1
      && os.systemd.sockets.keyveil-gpg-agent.socketConfig.SocketUser == "keyveil-gpg"
      && os.systemd.sockets.keyveil-gpg-agent.socketConfig.SocketMode == "0600"
      && os.systemd.services.keyveil-credential-lease.serviceConfig.User == "fixture";
  };
}
