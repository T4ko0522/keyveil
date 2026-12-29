{
  pkgs,
  userCompositor,
  niri,
  sway,
  swayPackage,
}:
let
  # Let NixOS apply its own launcher options. Matching the inputs alone
  # would also accept a custom wrapper that runs a different executable.
  standardSway = swayPackage.apply swayPackage.default;
  unwrapped = pkgs.sway-unwrapped.overrideAttrs {
    isNixOS = true;
    enableXWayland = sway.xwayland.enable;
  };
in
if userCompositor != null then
  userCompositor
else if niri.enable == sway.enable then
  null
else if niri.enable then
  {
    executable = "${niri.package}/bin/niri";
    placement = "user-manager";
  }
else if
  sway ? package
  && sway ? xwayland.enable
  && swayPackage ? apply
  && (swayPackage.default or null) != null
  && sway.package != null
  && sway.package == standardSway
  && builtins.elem (toString unwrapped) (standardSway.paths or [ ])
then
  {
    executable = "${unwrapped}/bin/sway";
    placement = "session";
  }
else
  null
