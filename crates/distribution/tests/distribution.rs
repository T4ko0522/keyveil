//! Inspect the actual Git flake snapshot, including local intent-to-add entries.
use std::{path::Path, process::Command};

#[test]
#[ignore = "requires Nix flakes and the Git checkout"]
fn flake_includes_every_credential_entry_point() {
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
            let src = (builtins.getFlake ("git+file://" + toString ./.)).outPath;
            in builtins.map (p: builtins.pathExists (src + "/crates/credentials/src/bin/" + p))
              [ "keyveil-gpg.rs" "keyveil-ssh-keygen.rs" "keyveil-pinentry.rs" "keyveil-ssh.rs" "keyveil-ssh-askpass.rs"
                "keyveil-git-askpass.rs" "keyveil-sudo-askpass.rs" "desktop/mod.rs"
                "keyveil-polkit-agent.rs" "keyveil-systemd-agent.rs" "caller/mod.rs"
                "keyveil-keyring.rs" "keyring/spawner.rs" ]
        "#,
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "nix eval failed");
    let present: Vec<bool> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(present, [true; 13]);
}

#[test]
#[ignore = "evaluates Nix package profiles without building them"]
fn packages_select_privileged_paths_at_build_time() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("nix")
        .current_dir(repo)
        .args([
            "eval", "--offline", "--impure", "--json", "--expr",
            r#"
            let p = (builtins.getFlake ("git+file://" + toString ./.)).packages.${builtins.currentSystem};
            in {
              sudo = p.default.KEYVEIL_SUDO_PROGRAM;
              standard = builtins.all (name: !(builtins.hasAttr ("KEYVEIL_" + name + "_PROGRAM") p.linux))
                [ "SUDO" "SYSTEMCTL" "CHGRP" "CHOWN" "CHMOD" "RM" ];
              common = p.default.KEYVEIL_SYSTEMD_RUN_PROGRAM == p.linux.KEYVEIL_SYSTEMD_RUN_PROGRAM;
              helpers = builtins.all (name:
                let key = "KEYVEIL_" + name + "_PROGRAM";
                in p.default.${key} == p.linux.${key})
                [ "GIT" "FULL_GIT" "GPG_AGENT" "SSH" "SSH_ADD" "SSH_KEYGEN" ];
              presenter = p.default.KEYVEIL_NH_PRESENTER ==
                "${p.keyveil-plugin-nh}/bin/.keyveil-nh-wrapped";
              distinct = p.default.drvPath != p.linux.drvPath;
            }
            "#,
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "nix eval failed");
    let profiles: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(profiles["sudo"], "/run/wrappers/bin/sudo");
    for key in ["standard", "common", "helpers", "presenter", "distinct"] {
        assert_eq!(profiles[key], true, "{key}");
    }
}
