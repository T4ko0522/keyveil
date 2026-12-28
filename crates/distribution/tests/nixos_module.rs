use std::process::Command;

#[test]
#[ignore = "evaluates NixOS and Home Manager without activating either"]
fn nixos_module_installs_package_without_enabling_authentication_or_user_services() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let expression = r#"
let
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 evaluate = enable: custom: (project.inputs.nixpkgs.lib.nixosSystem {
  system = builtins.currentSystem;
  modules = [ project.nixosModules.default {
   system.stateVersion = "26.05";
   services.keyveil = { inherit enable; } // pkgs.lib.optionalAttrs custom { package = pkgs.hello; };
  } ];
 }).config;
 base = evaluate false false;
 enabled = evaluate true false;
 custom = evaluate true true;
 hm = project.inputs.home-manager;
 home = (hm.lib.homeManagerConfiguration { inherit pkgs; modules = [ project.homeManagerModules.default {
  home.username = "keyveil-eval";
  home.homeDirectory = "/tmp/keyveil-eval";
  home.stateVersion = "26.05";
  services.keyveil.enable = true;
 } ]; }).config;
 package = project.packages.${builtins.currentSystem}.default;
in {
 disabled = !(builtins.elem package base.environment.systemPackages);
 enabled = builtins.elem package enabled.environment.systemPackages;
 custom = builtins.elem pkgs.hello custom.environment.systemPackages && !(builtins.elem package custom.environment.systemPackages);
 noGlobalUserService = !(enabled.systemd.user.services ? keyveild);
 noSystemService = !(enabled.systemd.services ? keyveild);
 noBrokers = builtins.all (name: !(builtins.hasAttr name enabled.systemd.sockets))
   [ "keyveil-sudo" "keyveil-ai-sudo-source" "keyveil-sudo-input" "keyveil-sudo-source" "keyveil-ssh" "keyveil-gpg" "keyveil-gpg-agent" "keyveil-git" "keyveil-credential-lease" ];
 noAuthChanges = base.security.pam.services.sudo.text == enabled.security.pam.services.sudo.text && base.environment.sessionVariables == enabled.environment.sessionVariables;
 homeService = toString home.xdg.configFile."systemd/user/keyveild.service".source == "${package}/lib/systemd/user/keyveild.service";
 samePackage = home.services.keyveil.package.drvPath == enabled.services.keyveil.package.drvPath;
}
"#;
    let output = Command::new("nix")
        .current_dir(repo)
        .args(["eval", "--json", "--impure", "--expr", expression])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    for (name, value) in result.as_object().unwrap() {
        assert_eq!(value, true, "{name}");
    }
}
