{ self }:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.keyveil;
in
{
  options.services.keyveil = {
    enable = lib.mkEnableOption "Keyveil system-wide package availability";
    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "inputs.keyveil.packages.\${pkgs.stdenv.hostPlatform.system}.default";
      description = "Keyveil package. Per-user startup and authentication integrations are configured with the Home Manager module.";
    };
  };
  config = lib.mkIf cfg.enable {
    environment.systemPackages = [ cfg.package ];
  };
}
