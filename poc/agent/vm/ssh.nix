{
  testApproval,
  testProduct ? false,
}:
{ pkgs, lib, ... }:
let
  alternate = pkgs.writeText "keyveil-alternate-sshd" ''
    ListenAddress 127.0.0.1:2223
    HostKey /run/keyveil-ssh/alternate
    PidFile /run/keyveil-ssh/alternate.pid
    AllowUsers keyveil-ssh
    AuthorizedKeysFile /run/keyveil-ssh/identity.pub
    AuthenticationMethods publickey
    UsePAM yes
    PermitRootLogin no
    DisableForwarding yes
    PermitTTY no
    PermitUserRC no
  '';
  probe =
    pkgs.runCommand "keyveil-ssh-vm-probe"
      {
        nativeBuildInputs = [
          pkgs.rustc
          pkgs.stdenv.cc
        ];
      }
      ''
        mkdir -p "$out/bin"
        cp ${./ssh.rs} ssh.rs
        cp ${./approval.rs} approval.rs
        rustc --edition=2024 ssh.rs -o "$out/bin/keyveil-ssh-probe"
      '';
in
{
  system.build.keyveilSshProbe = probe;
  environment.systemPackages = [
    probe
    pkgs.openssh
    pkgs.util-linux
    pkgs.coreutils
  ];
  users.groups.keyveil-ssh = { };
  users.users.keyveil-audit = lib.mkIf testApproval {
    isNormalUser = true;
    uid = 1102;
    group = "keyveil-ssh";
    home = "/home/keyveil-audit";
    createHome = true;
  };
  users.users.keyveil-ssh = {
    isNormalUser = true;
    uid = 1101;
    group = "keyveil-ssh";
    home = "/home/keyveil-ssh";
    createHome = true;
    initialPassword = "keyveil-ssh-fixture";
  };
  security.sudo.extraRules =
    (lib.optionals (!testProduct) [
      {
        users = [ "keyveil-ssh" ];
        runAs = "root";
        commands = [
          {
            command = "${probe}/bin/keyveil-ssh-probe payload *";
            options = [ "PASSWD" ];
          }
        ];
      }
    ])
    ++ (lib.optionals testProduct [
      {
        users = [ "keyveil-ssh" ];
        runAs = "root";
        commands = [
          {
            command = "/run/current-system/sw/bin/keyveil-vm-probe product-payload *";
            options = [ "NOPASSWD" ];
          }
          {
            command = "/run/current-system/sw/bin/keyveil-vm-probe product-payload auth-*";
            options = [ "PASSWD" ];
          }
        ];
      }
    ]);
  security.sudo.extraConfig = ''
    Defaults:keyveil-ssh timestamp_type=global, timestamp_timeout=1, passwd_tries=1, lecture=never
  '';
  services.openssh = {
    enable = true;
    generateHostKeys = false;
    openFirewall = false;
    listenAddresses = [
      {
        addr = "127.0.0.1";
        port = 2222;
      }
    ];
    hostKeys = [
      {
        type = "ed25519";
        path = "/run/keyveil-ssh/host";
      }
    ];
    settings = {
      AllowUsers = [ "keyveil-ssh" ] ++ lib.optional testApproval "keyveil-audit";
      AuthorizedKeysFile = "/run/keyveil-ssh/identity.pub";
      AuthenticationMethods = "publickey";
      PasswordAuthentication = false;
      KbdInteractiveAuthentication = false;
      PermitRootLogin = "no";
      PermitUserRC = false;
      PermitUserEnvironment = false;
      AllowTcpForwarding = false;
      AllowAgentForwarding = false;
      X11Forwarding = false;
      PermitTTY = false;
      UsePAM = true;
    };
  };
  systemd.services.keyveil-ssh-fixture = {
    before = [ "sshd.service" ];
    requiredBy = [ "sshd.service" ];
    serviceConfig = {
      Type = "oneshot";
      RemainAfterExit = true;
      ExecStart = "${probe}/bin/keyveil-ssh-probe prepare${
        if testProduct then "-product" else lib.optionalString testApproval "-approval"
      }";
    };
  };
  systemd.services.keyveil-alternate-sshd = lib.mkIf testApproval {
    before = [ "keyveil-local.service" ];
    requiredBy = [ "keyveil-local.service" ];
    after = [
      "keyveil-ssh-fixture.service"
      "sshd.service"
    ];
    requires = [
      "keyveil-ssh-fixture.service"
      "sshd.service"
    ];
    serviceConfig.ExecStart = "${pkgs.openssh}/bin/sshd -D -f ${alternate}";
  };
  systemd.services.sshd = {
    after = [ "keyveil-ssh-fixture.service" ];
    requires = [ "keyveil-ssh-fixture.service" ];
  };
}
