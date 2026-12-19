{ config, lib, ... }:
let
  cfg = config.services.keyveil;
in
{
  options.services.keyveil = {
    enable = lib.mkEnableOption "Keyveil";
    installSkill = lib.mkEnableOption "Keyveil Agent Skill";
    package = lib.mkOption {
      type = lib.types.package;
      description = "Keyveil package containing keyveild and keyveil";
    };
  };
  config = lib.mkIf cfg.enable {
    xdg.dataFile."keyveil/skills/keyveil-sudo/SKILL.md" = lib.mkIf cfg.installSkill {
      source = "${cfg.package}/share/keyveil/skills/keyveil-sudo/SKILL.md";
    };
    home.packages = [ cfg.package ];
    systemd.user.services.keyveild = {
      Unit = {
        Description = "Keyveil display request manager";
        PartOf = [ "graphical-session.target" ];
        After = [ "graphical-session.target" ];
      };
      Service = {
        ExecStart = "${cfg.package}/bin/keyveild";
        Restart = "on-failure";
        UMask = "0077";
        RuntimeDirectory = "keyveil";
        RuntimeDirectoryMode = "0700";
        NoNewPrivileges = true;
      };
      Install.WantedBy = [ "graphical-session.target" ];
    };
  };
}
