//! Exercise the release artifact without changing user settings.
use std::{fs, os::unix::fs::symlink, path::PathBuf, process::Command};

#[test]
#[ignore = "requires KEYVEIL_TEST_IMAGE and a standard Linux host"]
fn appimage_dispatches_helpers_and_exports_stable_paths() {
    let image = PathBuf::from(std::env::var_os("KEYVEIL_TEST_IMAGE").unwrap());
    let dir = std::env::temp_dir().join(format!("keyveil-image-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let installed = dir.join("Keyveil.AppImage");
    fs::copy(image, &installed).unwrap();
    let run = |name: &str, args: &[&str]| {
        Command::new(dir.join(name))
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &dir)
            .env("XDG_RUNTIME_DIR", &dir)
            .env("APPIMAGE_EXTRACT_AND_RUN", "1")
            .current_dir(&dir)
            .output()
            .unwrap()
    };
    assert!(run("Keyveil.AppImage", &["integrations"]).status.success());
    assert!(
        !run("Keyveil.AppImage", &["export", "systemd"])
            .status
            .success()
    );
    for name in ["keyveil", "keyveild", "keyveil-gpg", "keyveil-pinentry"] {
        symlink("Keyveil.AppImage", dir.join(name)).unwrap();
    }
    for (kind, name) in [("systemd", "keyveild"), ("git-signing", "keyveil-gpg")] {
        let out = run("keyveil", &["export", kind]);
        if kind == "systemd" {
            assert!(
                String::from_utf8_lossy(&out.stdout)
                    .contains("Environment=APPIMAGE_EXTRACT_AND_RUN=1\n")
            );
        }
        assert!(out.status.success(), "{out:?}");
        assert!(
            String::from_utf8(out.stdout)
                .unwrap()
                .contains(dir.join(name).to_str().unwrap())
        );
    }
    let out = run("keyveil-pinentry", &[]);
    assert!(out.stdout.starts_with(b"OK"), "{out:?}");
    // No session ID or --user flag: neither helper may register or start watching.
    for (name, diagnostic) in [
        ("keyveil-polkit-agent", "keyveil-polkit-agent:"),
        (
            "keyveil-systemd-agent",
            "systemd password agent unavailable",
        ),
    ] {
        symlink("Keyveil.AppImage", dir.join(name)).unwrap();
        let out = run(name, &[]);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(diagnostic),
            "{out:?}"
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires a FUSE capable Linux runner and KEYVEIL_TEST_IMAGE"]
fn appimage_starts_with_fuse() {
    let image = fs::canonicalize(std::env::var_os("KEYVEIL_TEST_IMAGE").unwrap()).unwrap();
    let dir = std::env::temp_dir().join(format!("keyveil-fuse-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let out = Command::new(image)
        .arg("integrations")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &dir)
        .current_dir(&dir)
        .output()
        .unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(out.status.success(), "{out:?}");
}
