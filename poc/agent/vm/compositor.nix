{ pkgs, ... }:
let
  config = pkgs.writeText "keyveil-sway.conf" ''
    xwayland disable
    output * mode 1280x720
  '';
in
{
  environment.systemPackages = [
    pkgs.acl
    pkgs.sway-unwrapped
  ];
  environment.etc."keyveil-sudo-display".text = "keyveil-compositor.service\n";
  systemd.services.keyveil-compositor = {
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
      ExecStart = "${pkgs.coreutils}/bin/env XDG_RUNTIME_DIR=/run/keyveil-compositor ${pkgs.sway-unwrapped}/bin/sway -c ${config}";
      StandardOutput = "journal+console";
      StandardError = "journal+console";
      LimitCORE = 0;
    };
  };
}
