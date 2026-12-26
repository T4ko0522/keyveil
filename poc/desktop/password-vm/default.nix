{
  agent,
  project ? builtins.getFlake ("git+file://" + toString ../../..),
}:
let
  source = project.inputs.nixpkgs;
  system = "x86_64-linux";
  pkgs = import source { inherit system; };
  agentBinary = builtins.path {
    path = builtins.toPath agent;
    name = "keyveil-systemd-agent-unstripped";
  };
  package = pkgs.runCommand "keyveil-password-agent-fixture" { } ''
    mkdir -p "$out/bin"
    cp ${agentBinary} "$out/bin/keyveil-systemd-agent"
    chmod +w "$out/bin/keyveil-systemd-agent"
    ${pkgs.binutils}/bin/strip "$out/bin/keyveil-systemd-agent"
  '';
  probe =
    pkgs.runCommand "keyveil-password-agent-probe"
      {
        nativeBuildInputs = [
          pkgs.rustc
          pkgs.stdenv.cc
        ];
      }
      ''
        mkdir -p "$out/bin"
        rustc --edition=2024 ${./guest.rs} -o "$out/bin/probe"
      '';
  machine = source.lib.nixosSystem {
    inherit system;
    modules = [
      (import ../../microvm.nix { inherit project; })
      (import ../../../nix/nixos.nix { self = project; })
      {
        networking.hostName = "keyveil-password-fixture";
        microvm.mem = 768;
        microvm.vcpu = 1;
        users.mutableUsers = false;
        users.allowNoPasswordLogin = true;
        users.users.fixture1 = {
          isNormalUser = true;
          uid = 1001;
          group = "fixture1";
        };
        users.users.fixture2 = {
          isNormalUser = true;
          uid = 1002;
          group = "fixture2";
        };
        users.groups.fixture1.gid = 1001;
        users.groups.fixture2.gid = 1002;
        services.keyveil = {
          enable = true;
          inherit package;
          systemdPasswordAgent.users = [ "fixture1" ];
        };
        systemd.services.keyveil-password-probe = {
          environment.KEYVEIL_VM_ASK_PASSWORD = "${pkgs.systemd}/bin/systemd-ask-password";
          wantedBy = [ "multi-user.target" ];
          after = [ "sockets.target" ];
          serviceConfig = {
            Type = "oneshot";
            ExecStart = "${probe}/bin/probe";
            ExecStopPost = "${pkgs.systemd}/bin/systemctl --no-block poweroff";
            StandardOutput = "journal+console";
            StandardError = "journal+console";
            LimitCORE = 0;
          };
        };
      }
    ];
  };
in
machine.config.microvm.declaredRunner
