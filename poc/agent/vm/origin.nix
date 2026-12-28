{
  project ? builtins.getFlake ("git+file://" + toString ../../..),
  probeDir,
}:
let
  inherit (project.inputs) nixpkgs;
  machine = nixpkgs.lib.nixosSystem {
    system = "x86_64-linux";
    modules = [
      (import ../../microvm.nix { inherit project; })
      (
        { pkgs, ... }:
        let
          probe = "/run/keyveil-origin";
          home = "/var/lib/keyveil-gpg";
          settings = pkgs.writeText "managed-agent.conf" ''
            pinentry-program ${probe}
            no-allow-loopback-pinentry
            no-allow-external-cache
          '';
          owner = {
            User = "keyveil-gpg";
            Group = "keyveil-gpg";
            LimitCORE = 0;
            UMask = "0077";
            NoNewPrivileges = true;
            CapabilityBoundingSet = "";
          };
          logs = {
            StandardOutput = "journal+console";
            StandardError = "journal+console";
          };
        in
        {
          networking.hostName = "keyveil-test";
          environment.etc."keyveil-microvm-test".text = "keyveil-test-v1\n";
          environment.systemPackages = [
            pkgs.gnupg
            pkgs.stdenv.cc.cc.lib
          ];
          microvm.shares = [
            {
              tag = "probe";
              source = probeDir;
              mountPoint = "/run/keyveil-tests";
              readOnly = true;
              proto = "9p";
            }
          ];
          users.mutableUsers = false;
          users.allowNoPasswordLogin = true;
          users.users.fixture = {
            isNormalUser = true;
            uid = 1100;
          };
          users.users.keyveil-gpg = {
            isSystemUser = true;
            uid = 1302;
            group = "keyveil-gpg";
            inherit home;
          };
          users.groups.keyveil-gpg = { };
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
            serviceConfig = owner // {
              ExecStart = "${pkgs.gnupg}/bin/gpg-agent --homedir ${home} --options ${settings} --supervised";
            };
          };
          systemd.services.keyveil-origin-private = {
            after = [ "keyveil-gpg-agent.socket" ];
            requires = [ "keyveil-gpg-agent.socket" ];
            serviceConfig = logs // {
              Type = "oneshot";
              User = "fixture";
              ExecStartPre = "+${pkgs.coreutils}/bin/install -m0555 /run/keyveil-tests/microvm ${probe}";
              ExecStart = "${probe} private";
            };
          };
          systemd.services.keyveil-origin-test = {
            wantedBy = [ "multi-user.target" ];
            wants = [ "keyveil-origin-private.service" ];
            after = [ "keyveil-origin-private.service" ];
            serviceConfig =
              owner
              // logs
              // {
                RuntimeDirectory = "keyveil-origin-test";
                RuntimeDirectoryMode = "0700";
                ExecStart = "${probe} origin";
                ExecStopPost = "+${pkgs.systemd}/bin/systemctl --no-block poweroff";
                RuntimeMaxSec = 90;
              };
          };
        }
      )
    ];
  };
in
machine.config.microvm.declaredRunner
