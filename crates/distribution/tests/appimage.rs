//! Exercise the release artifact without changing user settings.
#[path = "support/standalone.rs"]
mod standalone;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
    process::Command,
};

#[test]
#[ignore = "requires KEYVEIL_TEST_IMAGE and a standard Linux host"]
fn appimage_dispatches_with_ai_sudo_binaries() {
    let image = fs::canonicalize(std::env::var_os("KEYVEIL_TEST_IMAGE").unwrap()).unwrap();
    let dir = std::env::temp_dir().join(format!("keyveil-ai-sudo-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for name in ["keyveil-ai-askpass", "keyveil-sudo-source"] {
        let path = format!("usr/bin/{name}");
        let out = Command::new(&image)
            .args(["--appimage-extract", &path])
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let binary = fs::symlink_metadata(dir.join("squashfs-root").join(&path))
            .unwrap_or_else(|e| panic!("{path}: {e}"));
        assert!(binary.is_file() && binary.permissions().mode() & 0o111 != 0);
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires KEYVEIL_TEST_IMAGE and a standard Linux host"]
fn appimage_dispatches_services_plan_without_installing() {
    let image = fs::canonicalize(std::env::var_os("KEYVEIL_TEST_IMAGE").unwrap()).unwrap();
    let dir = std::env::temp_dir().join(format!("keyveil-plan-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let config = dir.join("service configuration.json");
    fs::write(
        &config,
        r#"{
            "uid": 1000,
            "compositor_unit": "desktop.service",
            "wayland_socket": "/run/desktop/wayland-0",
            "ai_sudo": true, "sudo": true, "openpgp": true,
            "ssh": {"keys": ["main"], "destinations": {}},
            "git": {
                "repositories": ["https://example.org/a.git"],
                "ca_file": "/etc/ssl/certs/ca-certificates.crt"
            }
        }"#,
    )
    .unwrap();
    let preview = || {
        let out = Command::new(&image)
            .args(["services", "plan"])
            .arg(&config)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &dir)
            .env("APPIMAGE_EXTRACT_AND_RUN", "1")
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let plan = preview();
    assert!(!plan.contains("keyveil-display-connect"));
    for file in [
        "/opt/keyveil/bin/keyveild",
        "/opt/keyveil/bin/keyveil-ai-askpass",
        "/opt/keyveil/bin/keyveil-sudo-askpass",
        "/opt/keyveil/bin/keyveil-credential-broker",
        "/opt/keyveil/bin/keyveil-sudo-source",
        "/opt/keyveil/bin/keyveil-git-publish",
        "/etc/systemd/system/keyveil-sudo.socket",
        "/etc/systemd/system/keyveil-ai-sudo-source.socket",
        "/etc/systemd/system/keyveil-ai-sudo-source@.service",
        "/etc/systemd/system/keyveil-sudo-source.socket",
        "/etc/systemd/system/keyveil-sudo-input.socket",
        "/etc/systemd/system/keyveil-gpg.socket",
        "/etc/systemd/system/keyveil-ssh.socket",
        "/etc/systemd/system/keyveil-git.socket",
    ] {
        assert_eq!(
            plan.lines().filter(|line| *line == file).count(),
            1,
            "{file} in {plan}"
        );
    }
    fs::write(
        &config,
        r#"{"uid":1000,"ai_sudo":true,"sudo":true,
            "user_compositor":{"executable":"/usr/bin/sway","placement":"session"}}"#,
    )
    .unwrap();
    let plan = preview();
    fs::remove_dir_all(dir).unwrap();
    for file in [
        "/opt/keyveil/bin/keyveil-display-connect",
        "/etc/keyveil/compositor.json",
        "/etc/systemd/system/keyveil-sudo-input-display.socket",
        "/etc/systemd/system/keyveil-sudo-display@.service",
        "/etc/systemd/system/keyveil-ai-sudo-source.socket",
    ] {
        assert!(plan.lines().any(|path| path == file), "missing {file}");
    }
}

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
    for name in standalone::CLIENTS {
        symlink("Keyveil.AppImage", dir.join(name)).unwrap();
    }
    let export = |kind: &str| {
        let out = run("keyveil", &["export", kind]);
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let unit = export("systemd");
    let daemon = dir.join("keyveild");
    assert!(unit.contains("Environment=APPIMAGE_EXTRACT_AND_RUN=1\n"));
    for setting in [
        "PrivateTmp=true",
        "ProtectSystem=strict",
        "ProtectHome=read-only",
    ] {
        assert!(unit.lines().any(|line| line == setting), "{setting}");
    }
    assert!(unit.contains(&format!("ExecStart=\"{}\"", daemon.display())));
    assert!(unit.contains(&format!(
        " --setenv=APPIMAGE_EXTRACT_AND_RUN=1 -- \"{}\" --restart-when-idle $MAINPID",
        daemon.display()
    )));
    let git = export("git-signing");
    assert!(git.contains(
        "# Without FUSE, set APPIMAGE_EXTRACT_AND_RUN=1 in the environment that launches Git.\n"
    ));
    assert!(git.contains("# Example: APPIMAGE_EXTRACT_AND_RUN=1 git commit -S\n"));
    for name in ["keyveil-gpg", "keyveil-ssh-keygen"] {
        assert!(git.contains(dir.join(name).to_str().unwrap()));
    }
    let out = run("keyveil", &["agents", "install", "claude", "--apply"]);
    assert!(out.status.success(), "{out:?}");
    let settings = fs::read_to_string(dir.join(".claude/settings.json")).unwrap();
    assert!(settings.contains(&format!(
        "{} pre-tool-use claude",
        dir.join("keyveil").display()
    )));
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
    standalone::verify(&dir, &dir);
    for name in standalone::CLIENTS {
        fs::remove_file(dir.join(name)).unwrap();
    }
    assert!(
        !run("Keyveil.AppImage", &["export", "git-signing"])
            .status
            .success()
    );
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

#[test]
fn app_run_routes_services_only_from_the_main_entry_point() {
    let repo = option_env!("CARGO_MANIFEST_DIR")
        .map(|dir| PathBuf::from(dir).join("../.."))
        .unwrap_or_else(|| std::env::current_dir().unwrap());
    let dir = std::env::temp_dir().join(format!("keyveil-services-{}", std::process::id()));
    fs::create_dir_all(dir.join("usr/bin")).unwrap();
    symlink(
        std::env::current_exe().unwrap(),
        dir.join("usr/bin/keyveil-services"),
    )
    .unwrap();
    let run = |name: &str| {
        Command::new("/bin/sh")
            .arg(repo.join("packaging/appimage/AppRun"))
            .env_clear()
            .env("APPDIR", &dir)
            .env("APPIMAGE", dir.join("Keyveil.AppImage"))
            .env("ARGV0", dir.join(name))
            .args(["services", "--list"])
            .output()
            .unwrap()
    };
    let expected = Command::new(std::env::current_exe().unwrap())
        .arg("--list")
        .output()
        .unwrap();
    for name in ["Keyveil.AppImage", "keyveil"] {
        let out = run(name);
        assert!(out.status.success(), "{out:?}");
        // If AppRun forwarded the subcommand, libtest would filter by "services".
        assert_eq!(out.stdout, expected.stdout);
    }
    for name in [
        "keyveild",
        "keyveil-sudo-askpass",
        "keyveil-ai-askpass",
        "keyveil-display-connect",
        "git-remote-keyveil",
        "keyveil-credential-broker",
        "keyveil-git-publish",
        "keyveil-sudo-source",
    ] {
        assert!(!run(name).status.success(), "{name} selected the installer");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn app_run_selects_the_new_operation_clients() {
    let repo = option_env!("CARGO_MANIFEST_DIR")
        .map(|dir| PathBuf::from(dir).join("../.."))
        .unwrap_or_else(|| std::env::current_dir().unwrap());
    let dir = std::env::temp_dir().join(format!("keyveil-dispatch-{}", std::process::id()));
    fs::create_dir_all(dir.join("usr/bin")).unwrap();
    for name in ["keyveil-ssh-add", "git-remote-keyveil"] {
        symlink(
            std::env::current_exe().unwrap(),
            dir.join("usr/bin").join(name),
        )
        .unwrap();
        let status = Command::new("/bin/sh")
            .arg(repo.join("packaging/appimage/AppRun"))
            .env_clear()
            .env("APPDIR", &dir)
            .env("APPIMAGE", dir.join("test.AppImage"))
            .env("ARGV0", dir.join(name))
            .arg("--list")
            .output()
            .unwrap()
            .status;
        assert!(status.success(), "{name} was not dispatched");
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn app_run_dispatches_bundled_plugins() {
    let repo = option_env!("CARGO_MANIFEST_DIR")
        .map(|dir| PathBuf::from(dir).join("../.."))
        .unwrap_or_else(|| std::env::current_dir().unwrap());
    let dir = std::env::temp_dir().join(format!("keyveil-plugin-test-{}", std::process::id()));
    for (id, name) in [
        ("ssh", "ssh"),
        ("age", "age-plugin-yubikey"),
        ("pkcs11", "pkcs11-tool"),
        ("pkcs11", "yubico-piv-tool"),
    ] {
        let bin = dir.join("usr/libexec/keyveil/plugins").join(id).join("bin");
        fs::create_dir_all(&bin).unwrap();
        symlink(std::env::current_exe().unwrap(), bin.join(name)).unwrap();
        let out = Command::new("/bin/sh")
            .arg(repo.join("packaging/appimage/AppRun"))
            .env_clear()
            .env("APPDIR", &dir)
            .env("APPIMAGE", dir.join("Keyveil.AppImage"))
            .env("ARGV0", dir.join(name))
            .arg("--list")
            .output()
            .unwrap();
        assert!(out.status.success(), "{name}: {out:?}");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires KEYVEIL_TEST_IMAGE and a standard Linux host"]
fn appimage_dispatches_plugins_after_the_original_mount_is_gone() {
    let image = fs::canonicalize(std::env::var_os("KEYVEIL_TEST_IMAGE").unwrap()).unwrap();
    let dir = std::env::temp_dir().join(format!("keyveil-bundle-{}", std::process::id()));
    let config = dir.join(".config/keyveil/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(
        &config,
        "[plugins]\nssh.enable=true\nage.enable=true\npkcs11.enable=true",
    )
    .unwrap();
    let run = |path: &std::path::Path, args: &[&str]| {
        let out = Command::new(path)
            .args(args)
            .env_clear()
            .env("HOME", &dir)
            .env("APPIMAGE_EXTRACT_AND_RUN", "1")
            .env("PATH", "/usr/bin:/bin")
            .output()
            .unwrap();
        if args == ["--show-info"] {
            // OpenSC returns 1 after printing module information on hosts without slots.
            assert!(out.stdout.starts_with(b"Cryptoki version "), "{out:?}");
            assert!(
                out.status.success()
                    || (out.status.code() == Some(1)
                        && String::from_utf8_lossy(&out.stderr).contains("No slots.")),
                "{out:?}"
            );
        } else {
            assert!(out.status.success(), "{path:?}: {out:?}");
        }
    };
    run(&image, &["plugins", "apply"]);
    let bin = dir.join(".local/share/keyveil/current/bin");
    for (name, arg) in [
        ("ssh", "-V"),
        ("age-plugin-yubikey", "--help"),
        ("yubico-piv-tool", "--version"),
        ("pkcs11-tool", "--show-info"),
    ] {
        let path = bin.join(name);
        assert_eq!(fs::read_link(&path).unwrap(), image);
        run(&path, &[arg]);
    }
    fs::write(config, "").unwrap();
    run(&image, &["plugins", "apply"]);
    assert_eq!(fs::read_dir(bin).unwrap().count(), 0);
    fs::remove_dir_all(dir).unwrap();
}
