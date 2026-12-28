{
  project ? builtins.getFlake ("git+file://" + toString ../../..),
  probeDir,
  packaged ? false,
  testPassword ? false,
}:
let
  inherit (project.inputs) nixpkgs;
  system = "x86_64-linux";
  shell = project.devShells.${system}.default;
  keyveil =
    if packaged then
      project.packages.${system}.default
    else
      import ./nh-programs.nix { inherit project; };
  plugin = project.packages.${system}.keyveil-plugin-nh;
  # The boot generation carries the destination as a real store reference.
  # Neither generation shares a writable mount or network with the host.
  machine =
    switched:
    nixpkgs.lib.nixosSystem {
      inherit system;
      modules = [
        (import ../../microvm.nix { inherit project; })
        ./compositor.nix
        (import ../../../nix/nixos.nix { self = project; })
        (
          { pkgs, lib, ... }:
          let
            probe = "/run/keyveil-nh-probe";
            display = {
              inherit (shell) KEYVEIL_FONT KEYVEIL_CODE_FONT;
              LD_LIBRARY_PATH = shell.LD_LIBRARY_PATH + ":" + pkgs.lib.makeLibraryPath [ pkgs.stdenv.cc.cc.lib ];
              VK_DRIVER_FILES = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json";
            };
          in
          {
            networking.hostName = "keyveil-test";
            # microvm.nix omits switch-to-configuration in disposable guests.
            system.switch.enable = true;
            microvm = {
              # Only the stripped Rust test driver is visible, read-only.
              shares = [
                {
                  tag = "probe";
                  source = probeDir;
                  mountPoint = "/run/keyveil-tests";
                  readOnly = true;
                  proto = "9p";
                }
              ];
              registerClosure = true;
              writableStoreOverlay = "/nix/.rw-store";
              mem = 3072;
            };
            fileSystems."/nix/.rw-store" = {
              device = "tmpfs";
              fsType = "tmpfs";
              neededForBoot = true;
            };
            nix.enable = lib.mkForce true;
            nix.settings = {
              experimental-features = [
                "nix-command"
                "flakes"
              ];
              substituters = lib.mkForce [ ];
              flake-registry = "";
            };
            environment.etc."keyveil-microvm-test".text = "keyveil-test-v1\n";
            environment.etc."keyveil-nh-password-test" = lib.mkIf testPassword { text = "enabled\n"; };
            environment.etc."keyveil-nh-target" = lib.mkIf (!switched) {
              text = "${(machine true).config.system.build.toplevel}\n";
            };
            environment.etc."keyveil-nh-applied" = lib.mkIf switched { text = "second\n"; };
            environment.systemPackages = [
              plugin
              (if switched then pkgs.hello else pkgs.tree)
            ]
            ++ lib.optionals testPassword [
              (lib.getBin pkgs.libxkbcommon)
              pkgs.grim
            ];
            users.mutableUsers = false;
            users.allowNoPasswordLogin = true;
            users.users.fixture = {
              isNormalUser = true;
              uid = 1100;
              # Disposable fixture password, valid only in the guest.
              initialPassword = lib.mkIf testPassword "917346";
            };
            services.keyveil = {
              enable = true;
              package = keyveil;
              sudoBroker = {
                enable = true;
                user = "fixture";
                compositorUnit = "keyveil-compositor.service";
                waylandSocket = "/run/keyveil-compositor/selected";
              };
            };
            systemd.services."keyveil-sudo@".environment =
              if packaged then { inherit (display) VK_DRIVER_FILES; } else display;
            security.sudo-rs.enable = false;
            security.sudo = {
              enable = true;
              extraRules = [
                {
                  users = [ "fixture" ];
                  runAs = "root";
                  commands = [ "${pkgs.nh}/bin/nh __privileged *" ];
                }
              ];
            };
            security.pam.services.sudo.rules.auth.keyveil-probe = lib.mkIf (!testPassword) {
              order = 1;
              control = "[success=done default=die]";
              modulePath = "${pkgs.pam}/lib/security/pam_exec.so";
              args = [
                "quiet"
                "seteuid"
                probe
                "pam"
              ];
            };
            systemd.tmpfiles.rules = [ "d /run/keyveil-observation 0755 root root -" ];
            systemd.services.keyveil-nh-test = {
              wantedBy = [ "multi-user.target" ];
              requires = [
                "keyveil-compositor.service"
                "nix-daemon.socket"
              ];
              after = [
                "keyveil-compositor.service"
                "nix-daemon.socket"
                "systemd-user-sessions.service"
              ];
              environment = display // {
                XDG_RUNTIME_DIR = "/run/user/1100";
                XDG_SESSION_TYPE = "wayland";
                DBUS_SESSION_BUS_ADDRESS = "unix:path=/run/user/1100/bus";
                PATH = lib.mkForce "/run/wrappers/bin:/run/current-system/sw/bin";
              };
              serviceConfig = {
                User = "fixture";
                PAMName = "login";
                ExecStartPre = "+${pkgs.coreutils}/bin/install -m0555 /run/keyveil-tests/microvm ${probe}";
                ExecStart = "${probe} local-nh";
                ExecStopPost = lib.optional testPassword "-+${probe} password-logs" ++ [
                  "+${pkgs.systemd}/bin/systemctl --no-block poweroff"
                ];
                RuntimeMaxSec = 150;
                StandardOutput = "journal+console";
                StandardError = "journal+console";
                LimitCORE = 0;
              };
            };
          }
        )
      ];
    };
in
(machine false).config.microvm.declaredRunner
