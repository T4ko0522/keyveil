//! Exercise package integration files in a temporary directory without activating them.
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, symlink},
    path::Path,
    process::Command,
};

#[test]
#[ignore = "requires Nix, a built keyveild, and systemd-analyze --user"]
fn package_installs_desktop_integration_files() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let daemon = repo.join("target/debug/keyveild").canonicalize().unwrap();
    let eval = Command::new("nix")
        .current_dir(&repo)
        .args(["eval", "--raw", ".#default.postInstall"])
        .output()
        .unwrap();
    assert!(eval.status.success());
    let phase = String::from_utf8(eval.stdout).unwrap();
    let integrations = &phase[phase
        .find("install -Dm644 integrations/claude/settings.json")
        .unwrap()..];
    let root = std::env::temp_dir().join(format!("keyveil-unit-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    struct Scratch<'a>(&'a Path);
    impl Drop for Scratch<'_> {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0);
        }
    }
    let _scratch = Scratch(&root);
    fs::create_dir(root.join("bin")).unwrap();
    let binary = root.join("bin/keyveild");
    symlink(daemon, &binary).unwrap();
    assert!(
        Command::new("bash")
            .args(["-eu", "-c", integrations])
            .current_dir(repo)
            .env("out", &root)
            .status()
            .unwrap()
            .success()
    );
    let icon = root.join("share/icons/hicolor/scalable/apps/keyveil.svg");
    assert_eq!(
        fs::read(icon).expect("missing Keyveil application icon"),
        include_bytes!("../../../assets/keyveil.svg")
    );
    let png = fs::read(root.join("share/icons/hicolor/128x128/apps/keyveil.png"))
        .expect("missing Keyveil notification icon");
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"));
    assert_eq!(&png[16..20], &128u32.to_be_bytes(), "PNG width");
    assert_eq!(&png[20..24], &128u32.to_be_bytes(), "PNG height");
    let hooks = fs::read(root.join("share/keyveil/integrations/claude/settings.json")).unwrap();
    let settings: serde_json::Value = serde_json::from_slice(&hooks).unwrap();
    for event in ["SessionStart", "PostModelSwitch", "SessionEnd"] {
        assert_eq!(
            settings["hooks"][event][0]["hooks"][0]["command"],
            format!("{}/bin/keyveil claude-hook", root.display())
        );
    }
    let path = root.join("lib/systemd/user/keyveild.service");
    let file = fs::read_to_string(&path).unwrap();
    assert!(
        file.lines()
            .any(|line| line == format!("ExecStart={}", binary.display()))
    );
    for directive in [
        "X-SwitchMethod=reload",
        "PrivateTmp=true",
        "ProtectSystem=strict",
        "ProtectHome=read-only",
        "RestrictAddressFamilies=AF_UNIX",
        "NoNewPrivileges=true",
        "WantedBy=graphical-session.target",
    ] {
        assert!(file.lines().any(|line| line == directive), "{directive}");
    }
    let reload = file
        .lines()
        .find_map(|line| line.strip_prefix("ExecReload="))
        .expect("upgrades must leave the current display lease alive");
    assert!(reload.starts_with('/'));
    assert!(reload.contains("/bin/systemd-run --user "));
    assert!(reload.contains(" --no-block "));
    assert!(reload.contains(" --property=After=keyveild.service "));
    assert!(reload.ends_with(&format!(
        " -- {} --restart-when-idle $MAINPID",
        binary.display()
    )));
    assert!(
        Command::new("systemd-analyze")
            .args(["--user", "verify"])
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}
