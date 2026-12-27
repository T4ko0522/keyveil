//! Exercise the Actions matrix against the actual flake without building packages.
use std::{collections::BTreeMap, path::Path, process::Command};

#[test]
#[ignore = "evaluates the Git flake and its CI plan with Nix"]
fn every_check_has_one_runner_and_independent_rust_builds_are_separate() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("nix")
        .current_dir(repo)
        .args([
            "eval",
            "--offline",
            "--impure",
            "--json",
            "--expr",
            r#"
            let
              checks = (builtins.getFlake ("git+file://" + toString ./.)).checks.x86_64-linux;
              plan = import ./nix/ci-checks.nix;
            in {
              names = builtins.attrNames checks;
              groups = plan checks;
            }
            "#,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let plan: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let names: Vec<String> = serde_json::from_value(plan["names"].clone()).unwrap();
    let groups: BTreeMap<String, Vec<String>> =
        serde_json::from_value(plan["groups"].clone()).unwrap();
    let mut assigned: Vec<_> = groups.values().flatten().cloned().collect();
    assigned.sort();
    assert_eq!(assigned, names);
    let builds = [
        "default",
        "linux",
        "preview",
        "keyveil-plugin-age",
        "keyveil-plugin-pkcs11",
        "keyveil-plugin-nh",
    ];
    for group in groups.values() {
        assert!(
            group
                .iter()
                .filter(|name| builds.contains(&name.as_str()))
                .count()
                <= 1
        );
        if group.iter().any(|name| name == "keyveil-plugin-ssh") {
            assert!(group.iter().any(|name| name == "default"));
        }
    }
}
