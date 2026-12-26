use std::process::Command;

#[test]
#[ignore = "evaluates Home Manager and package metadata without activation or builds"]
fn keyring_is_opt_in_and_preserves_the_existing_prompter() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("nix")
        .current_dir(repo)
        .args(["eval", "--json", "--impure", "--expr", r#"
let
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 evaluate = enable: keyring:
 let c = (project.inputs.home-manager.lib.homeManagerConfiguration {
  inherit pkgs;
  modules = [ project.homeManagerModules.default {
   home.username = "keyveil-eval";
   home.homeDirectory = "/tmp/keyveil-eval";
   home.stateVersion = "26.05";
   services.keyveil = { inherit enable; } // pkgs.lib.optionalAttrs (keyring != null) {
    gnomeKeyring = keyring;
   };
   services.gnome-keyring.enable = true;
   xdg.dataFile."dbus-1/services/org.gnome.keyring.SystemPrompter.service".text = "existing prompter";
  } ];
 }).config;
 in {
  service = c.systemd.user.services.keyveil-keyring or null;
  original = c.xdg.dataFile."dbus-1/services/org.gnome.keyring.SystemPrompter.service".text;
  keyringDaemon = c.services.gnome-keyring.enable;
  assertions = builtins.all (a: a.assertion) c.assertions;
 };
in {
 default = evaluate true null;
 enabled = evaluate true true;
 removed = evaluate true false;
 disabled = evaluate false true;
 package = toString project.packages.${builtins.currentSystem}.default;
}
"#])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    for case in ["default", "removed", "disabled"] {
        assert!(value[case]["service"].is_null(), "{case}: {}", value[case]);
    }
    let service = &value["enabled"]["service"];
    let package = value["package"].as_str().unwrap();
    assert_eq!(
        service["Service"]["ExecStart"],
        serde_json::json!([format!("{package}/bin/keyveil-keyring")])
    );
    assert_eq!(service["Service"]["Type"], "dbus");
    assert_eq!(
        service["Service"]["BusName"],
        "org.gnome.keyring.SystemPrompter"
    );
    assert_eq!(
        service["Unit"]["PartOf"],
        serde_json::json!(["graphical-session.target"])
    );
    assert_eq!(
        service["Install"]["WantedBy"],
        serde_json::json!(["graphical-session.target"])
    );
    assert!(service["Service"]["Restart"].is_null());
    for case in ["default", "enabled", "removed", "disabled"] {
        assert_eq!(value[case]["original"], "existing prompter");
        assert_eq!(value[case]["keyringDaemon"], true);
        assert_eq!(value[case]["assertions"], true);
    }
}
