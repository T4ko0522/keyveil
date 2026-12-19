use std::process::Command;
#[test]
#[ignore = "evaluates the real Home Manager flake without activating it"]
fn home_manager_service_and_skill_are_independent() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let expression = r#"
let
 hm = builtins.getFlake "github:nix-community/home-manager/3c830b3ed879d0919da958ec9f3e30ab54e736bc";
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 keyveil = project.packages.${builtins.currentSystem}.default;
 evaluate = enable: installSkill:
 let c = (hm.lib.homeManagerConfiguration { inherit pkgs; modules = [ project.homeManagerModules.default ({ lib, ... }: {
  home.username = "keyveil-eval";
  home.homeDirectory = "/tmp/keyveil-eval";
  home.stateVersion = "26.05";
  xdg.enable = true;
  services.keyveil = { inherit enable installSkill; } // lib.optionalAttrs enable { package = keyveil; };
 }) ]; }).config;
 in {
 packagePresent = builtins.elem keyveil c.home.packages;
 service = c.systemd.user.services.keyveild or null;
 skill = c.xdg.dataFile."keyveil/skills/keyveil-sudo/SKILL.md".source or null;
 assertionsPassed = builtins.all (a: a.assertion) c.assertions;
 };
in {
 packagePath = toString keyveil;
 disabled = evaluate false false;
 disabledWithSkill = evaluate false true;
 enabled = evaluate true false;
 withSkill = evaluate true true;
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
    let package = result["packagePath"].as_str().unwrap();
    assert!(package.starts_with("/nix/store/"));
    for name in ["disabled", "disabledWithSkill"] {
        let disabled = &result[name];
        assert_eq!(disabled["packagePresent"], false);
        assert!(disabled["service"].is_null() && disabled["skill"].is_null());
    }
    for name in ["enabled", "withSkill"] {
        let case = &result[name];
        assert_eq!(case["packagePresent"], true);
        let service = &case["service"];
        assert_eq!(service["Service"]["ExecStart"].as_array().unwrap().len(), 1);
        assert_eq!(
            service["Service"]["ExecStart"][0],
            format!("{package}/bin/keyveild")
        );
        assert_eq!(service["Service"]["Restart"], "on-failure");
        assert_eq!(service["Service"]["UMask"], "0077");
        assert_eq!(service["Service"]["RuntimeDirectory"], "keyveil");
        assert_eq!(service["Service"]["RuntimeDirectoryMode"], "0700");
        assert_eq!(service["Service"]["NoNewPrivileges"], true);
        for (section, key) in [
            ("Unit", "PartOf"),
            ("Unit", "After"),
            ("Install", "WantedBy"),
        ] {
            assert!(
                service[section][key]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v == "graphical-session.target")
            );
        }
    }
    assert!(result["enabled"]["skill"].is_null());
    assert_eq!(
        result["withSkill"]["skill"],
        format!("{package}/share/keyveil/skills/keyveil-sudo/SKILL.md")
    );
    for name in ["disabled", "disabledWithSkill", "enabled", "withSkill"] {
        assert_eq!(result[name]["assertionsPassed"], true);
    }
}
