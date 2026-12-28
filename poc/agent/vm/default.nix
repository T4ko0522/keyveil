{
  project ? builtins.getFlake ("git+file://" + toString ../../..),
  credentialDir ? null,
  testApproval ? false,
  testProduct ? false,
  testSudoOnly ? false,
}:
let
  inherit (project.inputs) nixpkgs;
  system = "x86_64-linux";
  shell = project.devShells.${system}.default;
  testSecrets = credentialDir != null && !testSudoOnly && !testApproval && !testProduct;
  testSSH = !testSecrets && !testSudoOnly;
  testBroker = !testSecrets && !testApproval && !testProduct;
  sshService = if testApproval || testProduct then "sshd.service" else "keyveil-ssh-observe.service";
  # Copy only the selected executables, never the checkout or a home directory.
  binary =
    path:
    builtins.path {
      path =
        if credentialDir != null then builtins.toPath (credentialDir + "/" + baseNameOf path) else path;
      name = "keyveil-vm-input";
    };
  machine = nixpkgs.lib.nixosSystem {
    inherit system;
    modules = [
      (import ../../microvm.nix { inherit project; })
      (nixpkgs.lib.optionalAttrs testSSH {
        imports = [ (import ./ssh.nix { inherit testApproval testProduct; }) ];
      })
      (
        {
          pkgs,
          config,
          lib,
          ...
        }:
        let
          programs =
            pkgs.runCommand "keyveil-vm-programs"
              {
                nativeBuildInputs = [ pkgs.binutils ];
                buildInputs = [
                  pkgs.systemd
                  pkgs.coreutils
                  pkgs.stdenv.cc.cc.lib
                ];
              }
              ''
                mkdir -p "$out/bin"
                strip -o "$out/bin/keyveil" ${binary ../../../target/debug/keyveil}
                strip -o "$out/bin/keyveild" ${binary ../../../target/debug/keyveild}
                strip -o "$out/bin/keyveil-polkit-agent" ${binary ../../../target/debug/keyveil-polkit-agent}
                strip -o "$out/bin/keyveil-vm-probe" ${binary ../../target/debug/microvm}
                ${lib.optionalString (testSecrets || testApproval) ''
                  strip -o "$out/bin/keyveil-ssh-askpass" ${binary ../../../target/debug/keyveil-ssh-askpass}
                ''}
                ${lib.optionalString testProduct ''
                  strip -o "$out/bin/keyveil-ssh-sudo" ${binary ../../../target/debug/keyveil-ssh-sudo}
                  # Keep the build-time executable paths in the guest store closure.
                  mkdir -p "$out/libexec"
                  ln -s ${pkgs.openssh}/bin/ssh "$out/libexec/ssh"
                  ln -s ${pkgs.coreutils}/bin/id "$out/libexec/id"
                ''}
                ${lib.optionalString testSecrets ''
                  strip -o "$out/bin/keyveil-pinentry" ${binary ../../../target/debug/keyveil-pinentry}
                  strip -o "$out/bin/keyveil-git-askpass" ${binary ../../../target/debug/keyveil-git-askpass}
                  strip -o "$out/bin/keyveil-sudo-askpass" ${binary ../../../target/debug/keyveil-sudo-askpass}
                  strip -o "$out/bin/keyveil-systemd-agent" ${binary ../../../target/debug/keyveil-systemd-agent}
                  mkdir -p "$out/libexec"
                  strip -o "$out/libexec/keyveil-plugin-age" ${binary ../../../target/debug/keyveil-plugin-age}
                  strip -o "$out/bin/keyveil-plugin-pkcs11" ${binary ../../../target/debug/keyveil-plugin-pkcs11}
                  # The real input helpers check the path of their direct parent.
                  for client in age-plugin-yubikey pkcs11-tool yubico-piv-tool; do
                    cp "$out/bin/keyveil-vm-probe" "$out/bin/$client"
                  done
                  chmod 0555 "$out/libexec/keyveil-plugin-age"
                ''}
                chmod 0555 "$out/bin/"*
              '';
          probe = "${programs}/bin/keyveil-vm-probe";
          swayConfig = pkgs.writeText "keyveil-sway.conf" ''
            xwayland disable
            output * mode 1280x720
          '';
        in
        {
          imports = lib.optional testBroker (
            import ../../../nix/sudo-broker.nix {
              inherit lib;
              package = programs;
              user = "fixture";
              uid = 1100;
              compositorUnit = "keyveil-compositor.service";
              waylandSocket = "/run/keyveil-compositor/selected";
            }
          );
          networking.hostName = "keyveil-test";
          environment.etc."keyveil-microvm-test".text = "keyveil-test-v1\n";
          environment.etc."keyveil-sudo-display" = lib.mkIf testBroker {
            text = "keyveil-compositor.service\n";
          };
          environment.systemPackages = [
            programs
            pkgs.sway-unwrapped
          ]
          ++ lib.optional testBroker pkgs.acl
          ++ (
            if testSecrets || testApproval || testProduct then
              [
                pkgs.grim
                pkgs.libxkbcommon
              ]
            else
              [
                pkgs.wtype
                pkgs.wl-clipboard
              ]
          );
          users.mutableUsers = false;
          users.allowNoPasswordLogin = true;
          users.users.fixture = {
            isNormalUser = true;
            uid = 1100;
            group = "fixture";
            # Public test input, valid only inside this guest.
            initialPassword = if testSecrets then "917346" else "aaaaa";
          };
          users.groups.fixture.gid = 1100;
          security.polkit = {
            enable = true;
            enablePkexecWrapper = true;
            extraConfig = ''
              polkit.addRule(function(action, subject) {
                if (action.id == "org.freedesktop.policykit.exec" &&
                    subject.user == "fixture" &&
                    (action.lookup("program") == "${pkgs.coreutils}/bin/id" ||
                     action.lookup("program") == "${pkgs.coreutils}/bin/coreutils") &&
                    action.lookup("command_line") == "${pkgs.coreutils}/bin/id -u") {
                  return polkit.Result.AUTH_SELF;
                }
              });
            '';
          };
          security.sudo-rs.enable = false;
          security.sudo = {
            enable = !testSecrets;
            extraRules = lib.optionals (!testSecrets) [
              {
                users = [ "fixture" ];
                runAs = "root";
                commands = [ "/run/current-system/sw/bin/keyveil-vm-probe payload *" ];
              }
            ];
          };
          # Keyveil intentionally has no interactive password input on this path.
          # A guest-only PAM event stands in for touching a security key.
          security.pam.services.sudo.rules.auth.keyveil-probe = lib.mkIf (!testSecrets) {
            order = 1;
            control = if testProduct then "[success=done default=die]" else "sufficient";
            modulePath = "${pkgs.pam}/lib/security/pam_exec.so";
            args = [
              "quiet"
              "seteuid"
              probe
              "pam"
            ];
          };
          systemd.tmpfiles.rules = [
            "d /run/keyveil-observation 0755 root root -"
          ]
          ++ lib.optionals testProduct [
            "d /run/keyveil-product-control 0755 fixture fixture -"
            "f /run/keyveil-product-control/config.toml 0644 fixture fixture -"
            "f /run/keyveil-product-control/mode 0644 fixture fixture -"
            "d /home/keyveil-ssh/.config 0755 keyveil-ssh keyveil-ssh -"
            "d /home/keyveil-ssh/.config/keyveil 0755 keyveil-ssh keyveil-ssh -"
            "L+ /home/keyveil-ssh/.config/keyveil/config.toml - - - - /run/keyveil-product-control/config.toml"
          ];
          systemd.services.keyveil-ssh-fixture.serviceConfig.ExecStartPost =
            lib.mkIf testApproval "${pkgs.coreutils}/bin/chown fixture /run/keyveil-ssh/identity";
          systemd.services.keyveil-ssh-observe = lib.mkIf (testSSH && !testApproval && !testProduct) {
            after = [
              "sshd.service"
              "systemd-user-sessions.service"
            ];
            requires = [ "sshd.service" ];
            serviceConfig = {
              Type = "oneshot";
              TimeoutStartSec = 60;
              ExecStart = "${config.system.build.keyveilSshProbe}/bin/keyveil-ssh-probe run";
              StandardOutput = "journal+console";
              StandardError = "journal+console";
              LimitCORE = 0;
            };
          };
          systemd.services."keyveil-sudo@" = lib.mkIf testBroker {
            environment = {
              inherit (shell) KEYVEIL_FONT KEYVEIL_CODE_FONT LD_LIBRARY_PATH;
              VK_DRIVER_FILES = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json";
            };
          };
          systemd.services.keyveil-compositor = lib.mkIf testBroker {
            wantedBy = [ "multi-user.target" ];
            after = [
              "systemd-user-sessions.service"
              "systemd-logind.service"
            ];
            requires = [ "systemd-logind.service" ];
            environment = {
              XDG_RUNTIME_DIR = "/run/user/1100";
              XDG_SESSION_TYPE = "wayland";
              WLR_BACKENDS = "headless";
              WLR_HEADLESS_OUTPUTS = "1";
              WLR_RENDERER = "pixman";
            };
            serviceConfig = {
              User = "fixture";
              PAMName = "login";
              RuntimeDirectory = "keyveil-compositor";
              RuntimeDirectoryMode = "0700";
              ExecStart = "${pkgs.coreutils}/bin/env XDG_RUNTIME_DIR=/run/keyveil-compositor ${pkgs.sway-unwrapped}/bin/sway -c ${swayConfig}";
              StandardOutput = "journal+console";
              StandardError = "journal+console";
              LimitCORE = 0;
            };
          };
          systemd.services.keyveil-local = {
            path = lib.optional testSecrets pkgs.libxkbcommon;
            wantedBy = [ "multi-user.target" ];
            wants = lib.optional testSSH sshService;
            after = [
              "systemd-user-sessions.service"
              "systemd-logind.service"
              "polkit.service"
            ]
            ++ lib.optional testSSH sshService
            ++ lib.optional testBroker "keyveil-compositor.service";
            requires = [
              "systemd-logind.service"
              "polkit.service"
            ]
            ++ lib.optional testBroker "keyveil-compositor.service";
            environment = {
              inherit (shell) KEYVEIL_FONT KEYVEIL_CODE_FONT;
              LD_LIBRARY_PATH =
                shell.LD_LIBRARY_PATH
                + ":"
                + pkgs.lib.makeLibraryPath [
                  pkgs.polkit
                  pkgs.glib
                ];
              KEYVEIL_VM_ID_PROGRAM = "${pkgs.coreutils}/bin/id";
              VK_DRIVER_FILES = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json";
              XDG_RUNTIME_DIR = "/run/user/1100";
              DBUS_SESSION_BUS_ADDRESS = "unix:path=/run/user/1100/bus";
              XDG_SESSION_TYPE = "wayland";
            };
            serviceConfig = {
              User = "fixture";
              PAMName = "login";
              Type = "oneshot";
              TimeoutStartSec = if testSecrets then 210 else 150;
              ExecStart = "${probe} ${
                if testSecrets then
                  "local-secrets"
                else if testApproval then
                  "local-approval"
                else if testProduct then
                  "local-product"
                else if testSudoOnly then
                  "local-sudo"
                else
                  "local"
              }";
              ExecStopPost = lib.optional testSecrets "-+${probe} logs" ++ [
                "+${pkgs.systemd}/bin/systemctl --no-block poweroff"
              ];
              StandardOutput = "journal+console";
              StandardError = "journal+console";
              LimitCORE = if testSecrets then "0:infinity" else "0";
            };
          };
        }
      )
    ];
  };
in
assert !(testApproval && testSudoOnly);
machine.config.microvm.declaredRunner
