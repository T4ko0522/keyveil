{
  project ? builtins.getFlake ("git+file://" + toString ../../..),
}:
let
  source = project.inputs.nixpkgs;
  system = "x86_64-linux";
  pkgs = import source { inherit system; };
  probe =
    pkgs.runCommand "keyveil-pam-probe"
      {
        nativeBuildInputs = [
          pkgs.rustc
          pkgs.stdenv.cc
        ];
      }
      ''
        mkdir -p $out/bin
        rustc --edition=2024 ${./guest.rs} -o $out/bin/probe
      '';
  machine = source.lib.nixosSystem {
    inherit system;
    modules = [
      (import ../../microvm.nix { inherit project; })
      {
        networking.hostName = "keyveil-pam-fixture";
        microvm.mem = 768;
        microvm.vcpu = 1;
        users.mutableUsers = false;
        users.allowNoPasswordLogin = true;
        users.users.fixture1 = {
          isNormalUser = true;
          uid = 1001;
          group = "fixture1";
          initialPassword = "fixture-one";
        };
        users.users.fixture2 = {
          isNormalUser = true;
          uid = 1002;
          group = "fixture2";
          initialPassword = "fixture-two";
        };
        users.groups.fixture1.gid = 1001;
        users.groups.fixture2.gid = 1002;
        security.polkit.enable = true;
        security.polkit.enablePkexecWrapper = true;
        security.polkit.extraConfig = ''
          polkit.addRule(function(action, subject) {
            if (action.id == "org.freedesktop.policykit.exec" &&
                (action.lookup("program") == "/run/current-system/sw/bin/id" ||
                 action.lookup("program") == "${pkgs.coreutils}/bin/id" ||
                 action.lookup("program") == "${pkgs.coreutils}/bin/coreutils") &&
                (subject.user == "fixture1" || subject.user == "fixture2")) {
              return polkit.Result.AUTH_SELF;
            }
          });
        '';
        systemd.services.keyveil-probe = {
          environment.KEYVEIL_VM_ID_PROGRAM = "${pkgs.coreutils}/bin/id";
          environment.KEYVEIL_VM_AGENT_PROGRAM = "${pkgs.polkit}/bin/pkttyagent";
          wantedBy = [ "multi-user.target" ];
          after = [
            "polkit.service"
            "systemd-user-sessions.service"
          ];
          requires = [ "polkit.service" ];
          serviceConfig = {
            Type = "oneshot";
            ExecStart = "${probe}/bin/probe";
            ExecStopPost = "${pkgs.systemd}/bin/systemctl --no-block poweroff";
            StandardOutput = "journal+console";
            StandardError = "journal+console";
          };
        };
      }
    ];
  };
in
machine.config.microvm.declaredRunner
