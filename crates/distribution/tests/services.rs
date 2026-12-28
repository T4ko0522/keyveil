use std::{
    fs,
    process::{Command, Output},
};

fn plan(config: &str) -> Output {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("config.json");
    fs::write(&path, config).unwrap();
    Command::new(env!("CARGO_BIN_EXE_keyveil-services"))
        .arg("plan")
        .arg(path)
        .output()
        .unwrap()
}

#[test]
fn ai_sudo_plan_includes_its_own_askpass_and_verifier() {
    let out = plan(
        r#"{"uid":1000,"compositor_unit":"desktop.service","wayland_socket":"/run/display/wayland-0","ai_sudo":true}"#,
    );
    assert!(out.status.success(), "{out:?}");
    let files = String::from_utf8(out.stdout).unwrap();
    for path in [
        "/opt/keyveil/bin/keyveil",
        "/opt/keyveil/bin/keyveild",
        "/opt/keyveil/bin/keyveil-ai-askpass",
        "/opt/keyveil/bin/keyveil-sudo-source",
        "/etc/systemd/system/keyveil-sudo.socket",
        "/etc/systemd/system/keyveil-ai-sudo-source.socket",
        "/etc/systemd/system/keyveil-ai-sudo-source@.service",
        "/etc/systemd/system/sockets.target.wants/keyveil-ai-sudo-source.socket",
        "/etc/sysusers.d/keyveil.conf",
    ] {
        assert!(files.lines().any(|line| line == path), "{files}");
    }
    assert!(!files.contains("credential-broker"));
    assert!(!files.contains("credential-lease"));
    assert!(!files.contains("keyveil-sudo-askpass"));
    assert!(!files.contains("keyveil-sudo-source.socket"));
}

#[test]
fn rejects_unsafe_or_ambiguous_system_configuration_before_printing_a_plan() {
    let valid = r#"{"uid":1000,"compositor_unit":"desktop.service","wayland_socket":"/run/display/wayland-0","sudo":true}"#;
    assert!(plan(valid).status.success());
    for (before, after) in [
        ("1000", "0"),
        ("desktop.service", "other.service\\nUser=root"),
        ("desktop.service", "%i.service"),
        ("desktop.service", "session.scope"),
        ("/run/display", "relative"),
        ("/run/display", "/tmp/../display"),
        ("/run/display", "/run/$USER"),
        ("/run/display", "/run/two words"),
        ("true", "false"),
        ("true", r#"true,"unknown":true"#),
        (
            "true",
            r#"true,"git":{"repositories":["https://token@example.org/foo"],"ca_file":"/ca"}"#,
        ),
        ("true", r#"true,"git":{"repositories":[],"ca_file":"/ca"}"#),
        (
            "true",
            r#"true,"ssh":{"keys":["../name"],"destinations":{}}"#,
        ),
    ] {
        let out = plan(&valid.replace(before, after));
        assert!(
            !out.status.success() && out.stdout.is_empty(),
            "{after}: {out:?}"
        );
    }
}

#[test]
fn credentials_include_only_selected_dependencies() {
    let out = plan(
        r#"{"uid":1000,"compositor_unit":"desktop.service","wayland_socket":"/run/display/wayland-0","sudo":true,"git":{"repositories":["https://example.org/path"],"ca_file":"/ca"}}"#,
    );
    assert!(out.status.success());
    let files = String::from_utf8(out.stdout).unwrap();
    for path in [
        "/etc/keyveil/git.json",
        "/opt/keyveil/bin/keyveil-credential-broker",
        "/opt/keyveil/bin/keyveil-git-askpass",
        "/opt/keyveil/bin/keyveil-git-publish",
        "/opt/keyveil/bin/keyveil-sudo-source",
        "/opt/keyveil/bin/keyveil-sudo-askpass",
        "/opt/keyveil/share/fonts/IBMPlexSansJP-Regular.ttf",
    ] {
        assert!(files.lines().any(|line| line == path), "{files}");
    }
    assert!(!files.contains("keyveil-ssh") && !files.contains("keyveil-gpg"));
    assert!(!files.contains("keyveil-ai-"));
}

#[test]
fn refuses_changes_outside_a_protected_appimage() {
    for args in [&["install", "/does-not-exist"][..], &["uninstall"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_keyveil-services"))
            .args(args)
            .env_remove("KEYVEIL_APPIMAGE")
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("root-managed AppImage"),
            "{out:?}"
        );
    }
}
