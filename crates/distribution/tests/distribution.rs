//! Inspect the actual Git flake snapshot, including local intent-to-add entries.
use std::{path::Path, process::Command};

#[test]
#[ignore = "requires Nix flakes and the Git checkout"]
fn flake_includes_every_credential_entry_point() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("nix")
        .current_dir(&repo)
        .args([
            "eval",
            "--offline",
            "--impure",
            "--raw",
            "--expr",
            r#"(builtins.getFlake ("git+file://" + toString ./.)).outPath"#,
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "nix eval failed");
    let snapshot = String::from_utf8(output.stdout).unwrap();
    let bin = Path::new("crates/credentials/src/bin");
    let packaged = Path::new(&snapshot).join(bin);
    for name in [
        "keyveil-credential-broker",
        "keyveil-sudo-source",
        "keyveil-ai-askpass",
        "keyveil-git-publish",
        "keyveil-ssh-add",
        "git-remote-keyveil",
    ] {
        assert!(packaged.join(format!("{name}.rs")).is_file(), "{name}");
    }
    let mut dirs = vec![repo.join(bin)];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let relative = path.strip_prefix(&repo).unwrap();
                assert!(
                    Path::new(&snapshot).join(relative).is_file(),
                    "missing {}",
                    relative.display()
                );
            }
        }
    }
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
              askpass = builtins.all (package:
                package.KEYVEIL_AI_ASKPASS_PROGRAM == "/run/current-system/sw/bin/keyveil-ai-askpass")
                [ p.default p.keyveil-plugin-nh ];
              standard = builtins.all (name: !(builtins.hasAttr ("KEYVEIL_" + name + "_PROGRAM") p.linux))
                [ "SUDO" "AI_ASKPASS" "SYSTEMCTL" "CHGRP" "CHOWN" "CHMOD" "RM" ];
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
    for key in [
        "askpass",
        "standard",
        "common",
        "helpers",
        "presenter",
        "distinct",
    ] {
        assert_eq!(profiles[key], true, "{key}");
    }
}
