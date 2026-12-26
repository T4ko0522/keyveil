# Give each independent Rust build a fresh runner. The SSH wrapper already
# depends on the default package. The module tests and AppImage tool are small.
checks:
let
  groups = {
    keyveil-plugin-ssh = "default";
    appimage = "modules";
    home-manager = "modules";
    nixos = "modules";
  };
in
builtins.groupBy (name: groups.${name} or name) (builtins.attrNames checks)
