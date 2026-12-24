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
  machine = import (source + "/nixos") {
    inherit system;
    configuration = { modulesPath, lib, ... }: {
      imports = [
        (modulesPath + "/virtualisation/qemu-vm.nix")
        (import ../../../nix/nixos.nix { self = project; })
      ];
      system.stateVersion = "26.11";
      networking.hostName = "keyveil-password-fixture";
      virtualisation.memorySize = 768;
      virtualisation.cores = 1;
      virtualisation.graphics = false;
      virtualisation.qemu.networkingOptions = lib.mkForce [ ];
      virtualisation.qemu.options = [ "-nic none" ];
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
    };
  };
in
machine.vm
