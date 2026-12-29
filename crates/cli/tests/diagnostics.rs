use std::{fs, process::Command};
fn inspect(home: &std::path::Path, cmd: &str) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_keyveil"));
    c.env_clear()
        .env("HOME", home)
        .env("PATH", home)
        .env("GIT_CEILING_DIRECTORIES", home.parent().unwrap())
        .current_dir(home)
        .env(
            "SSH_ASKPASS",
            home.join("private-marker/keyveil-ssh-askpass"),
        )
        .args([cmd, "--json"]);
    c
}

#[test]
fn doctor_is_read_only_and_never_prints_configuration_or_prompts() {
    let home = tempfile::tempdir().unwrap();
    let out = inspect(home.path(), "doctor").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stderr.is_empty());
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["daemon"], "unavailable");
    assert_eq!(report["wayland.layer_shell"], "unavailable");
    assert_eq!(report["ssh.askpass"], "unavailable");
    assert_eq!(report["sudo.askpass"], "unset");
    assert!(matches!(
        report["sudo.ai.broker"].as_str(),
        Some("socket" | "unavailable")
    ));
    assert!(report["pam.u2f"].is_string());
    assert!(!report.to_string().contains("private-marker"));
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn integrations_distinguishes_existing_handlers_without_starting_them() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    for helper in [
        "keyveil-pinentry",
        "keyveil-ssh-askpass",
        "keyveil-gpg",
        "other",
    ] {
        symlink(env!("CARGO_BIN_EXE_keyveil"), home.join(helper)).unwrap();
    }
    fs::create_dir(home.join(".gnupg")).unwrap();
    fs::write(
        home.join(".gnupg/gpg-agent.conf"),
        format!("pinentry-program {}/keyveil-pinentry\n", home.display()),
    )
    .unwrap();
    fs::write(
        home.join(".gitconfig"),
        "[gpg \"openpgp\"]\nprogram = keyveil-gpg\n",
    )
    .unwrap();
    let out = inspect(home, "integrations")
        .env("SSH_ASKPASS", home.join("keyveil-ssh-askpass"))
        .env("GIT_ASKPASS", home.join("other"))
        .output()
        .unwrap();
    assert!(out.status.success());
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["ssh.askpass"], "unmanaged");
    assert!(matches!(
        report["ssh.broker"].as_str(),
        Some("socket" | "unavailable")
    ));
    assert!(matches!(
        report["git.broker"].as_str(),
        Some("socket" | "unavailable")
    ));
    assert_eq!(report["git.askpass"], "other");
    assert_eq!(report["git.signing"], "configured");
    assert_eq!(report["gpg.pinentry"], "unmanaged");
    assert!(matches!(
        report["gpg.broker"].as_str(),
        Some("socket" | "unavailable")
    ));
    assert!(report.get("daemon").is_none());
    assert!(!home.join(".local").exists());
}

#[test]
fn git_overrides_are_applied_in_config_order() {
    let home = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(
        env!("CARGO_BIN_EXE_keyveil"),
        home.path().join("keyveil-gpg"),
    )
    .unwrap();
    fs::write(
        home.path().join(".gitconfig"),
        "[gpg \"openpgp\"]\nprogram = keyveil-gpg\n[gpg]\nprogram = missing-override\n",
    )
    .unwrap();
    let out = inspect(home.path(), "integrations").output().unwrap();
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["git.signing"], "unavailable");
}

#[test]
fn doctor_reports_bad_fonts_and_inactive_user_manager() {
    let home = tempfile::tempdir().unwrap();
    let out = inspect(home.path(), "doctor")
        .env("XDG_RUNTIME_DIR", home.path())
        .env("KEYVEIL_CODE_FONT", home.path().join("private-marker"))
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["fonts"], "unavailable");
    assert_eq!(report["systemd.user"], "unavailable");
    assert!(!report.to_string().contains("private-marker"));
}

#[test]
fn integrations_rejects_unknown_arguments_before_reading_config() {
    let home = tempfile::tempdir().unwrap();
    for cmd in ["doctor", "integrations"] {
        let out = inspect(home.path(), cmd).arg("--json").output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn integrations_must_not_write_git_trace_files() {
    let dir = tempfile::tempdir().unwrap();
    let trace = dir.path().join("private-trace");
    let result = inspect(dir.path(), "integrations")
        .env("GIT_TRACE", &trace)
        .env("GIT_TRACE2_EVENT", &trace)
        .output()
        .unwrap();
    assert!(result.status.success());
    assert!(!trace.exists());
}

#[test]
fn git_askpass_reports_the_effective_prompt_helper_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    for helper in ["keyveil-ssh-askpass", "keyveil-git-askpass"] {
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_keyveil"), home.join(helper)).unwrap();
    }
    let mut command = inspect(home, "integrations");
    command.env("SSH_ASKPASS", "keyveil-ssh-askpass");
    let status = |command: &mut Command| {
        let output = command.output().unwrap();
        assert!(output.status.success());
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        report["git.askpass"].clone()
    };
    assert_eq!(status(&mut command), "other");
    fs::write(
        home.join(".gitconfig"),
        "[core]\naskPass = keyveil-git-askpass\n",
    )
    .unwrap();
    assert_eq!(status(&mut command), "unmanaged");
    assert_eq!(status(command.env("GIT_ASKPASS", "missing")), "unavailable");
    assert_eq!(status(command.env("GIT_ASKPASS", "")), "disabled");
}

#[test]
fn doctor_distinguishes_system_fonts_from_missing_and_empty_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let mut command = inspect(dir.path(), "doctor");
    let probe = |command: &mut Command| {
        let out = command.output().unwrap();
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        report["fonts"].clone()
    };
    assert_eq!(probe(&mut command), "system");
    let empty = dir.path().join("empty.ttf");
    fs::write(&empty, []).unwrap();
    assert_eq!(probe(command.env("KEYVEIL_FONT", &empty)), "unavailable");
}

#[test]
fn doctor_rejects_a_config_pipe_without_waiting_for_a_writer() {
    use std::{
        ffi::CString,
        process::Stdio,
        time::{Duration, Instant},
    };
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".config/keyveil");
    fs::create_dir_all(&dir).unwrap();
    let path = CString::new(dir.join("config.toml").as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: path is a live NUL-terminated string inside our private test directory.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    let mut child = inspect(home.path(), "doctor")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("doctor blocked on a configuration pipe");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["config"], "unavailable");
}

#[test]
fn signing_scope_tracks_repository_overrides_without_exposing_the_path() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    fs::write(
        root.join(".gitconfig"),
        "[gpg \"openpgp\"]\nprogram = keyveil-gpg\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_keyveil"), root.join("keyveil-gpg")).unwrap();
    let run = || {
        let result = inspect(root, "integrations").output().unwrap();
        assert!(result.status.success());
        let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert!(!report.to_string().contains("private-marker"));
        report
    };
    assert_eq!(run()["git.signing.scope"], "global");
    let git = root.join(".git");
    for sub in ["objects", "refs"] {
        fs::create_dir_all(git.join(sub)).unwrap();
    }
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(git.join("config"), "[gpg]\nprogram = private-marker\n").unwrap();
    let report = run();
    assert_eq!(report["git.signing.scope"], "local");
    assert_eq!(report["git.signing"], "unavailable");
    fs::remove_file(git.join("config")).unwrap();
    assert_eq!(run()["git.signing"], "configured");
}

#[test]
fn portable_exports_bind_the_installed_siblings_without_activating_them() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir_in(
        std::path::Path::new(env!("CARGO_BIN_EXE_keyveil"))
            .parent()
            .unwrap(),
    )
    .unwrap();
    let dir = tmp.path().join("Keyveil テスト");
    fs::create_dir(&dir).unwrap();
    let exe = dir.join("keyveil");
    // A hard link ensures current_exe sees this installation, not the Cargo target.
    fs::hard_link(env!("CARGO_BIN_EXE_keyveil"), &exe).unwrap();
    let export = |kind: &str| {
        Command::new(&exe)
            .env_clear()
            .current_dir(&dir)
            .args(["export", kind])
            .output()
            .unwrap()
    };
    for kind in ["git-signing", "systemd", "invalid"] {
        let out = export(kind);
        assert!(!out.status.success() && out.stdout.is_empty());
    }
    for bin in ["keyveil-gpg", "keyveil-ssh-keygen", "keyveild"] {
        symlink(&exe, dir.join(bin)).unwrap();
    }
    let git = export("git-signing");
    assert!(git.status.success());
    assert!(String::from_utf8_lossy(&git.stdout).contains("[gpg \"ssh\"]\n\tprogram = "));
    assert!(!String::from_utf8_lossy(&git.stdout).contains("format"));
    assert!(!String::from_utf8_lossy(&git.stdout).contains("APPIMAGE_EXTRACT_AND_RUN"));
    let unit = export("systemd");
    assert!(unit.status.success());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 4);
    fs::write(dir.join(".gitconfig"), git.stdout).unwrap();
    let out = inspect(&dir, "integrations").output().unwrap();
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["git.signing.scope"], "global");
    assert_eq!(report["git.signing"], "configured");
    let service = String::from_utf8(unit.stdout).unwrap();
    assert_eq!(
        service,
        include_str!("../../../systemd/keyveild.service")
            .replace(
                "ExecStart=keyveild",
                &format!("ExecStart=\"{}/keyveild\"", dir.display())
            )
            .replace(
                " -- keyveild ",
                &format!(" -- \"{}/keyveild\" ", dir.display())
            )
    );
}

#[test]
fn common_session_setup_probes_wayland_without_importing_compositor_ipc() {
    // Model the documented import in a child process, without changing the user manager.
    let setup = include_str!("../../../prompts/compositor/common.md");
    let variables = setup
        .lines()
        .find_map(|line| line.strip_prefix("dbus-update-activation-environment --systemd "))
        .unwrap();
    let home = tempfile::tempdir().unwrap();
    let display = std::os::unix::net::UnixListener::bind(home.path().join("wayland-7")).unwrap();
    display.set_nonblocking(true).unwrap();
    let mut command = inspect(home.path(), "doctor");
    for variable in variables.split_whitespace() {
        let value = match variable {
            "XDG_RUNTIME_DIR" => home.path().as_os_str(),
            "XDG_SESSION_ID" => "keyveil-test".as_ref(),
            "WAYLAND_DISPLAY" => "wayland-7".as_ref(),
            "SWAYSOCK" | "NIRI_SOCKET" => "/inherited/socket".as_ref(),
            "HYPRLAND_INSTANCE_SIGNATURE" => "inherited".as_ref(),
            _ => panic!("unexpected variable in session setup: {variable}"),
        };
        command.env(variable, value);
    }
    let out = command.output().unwrap();
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["compositor.config"], "unset");
    assert!(display.accept().is_ok(), "doctor did not contact Wayland");
}

#[test]
fn doctor_reports_conflicting_compositor_settings_without_opening_either_socket() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("private-marker");
    let socket = std::os::unix::net::UnixListener::bind(&path).unwrap();
    socket.set_nonblocking(true).unwrap();
    let out = inspect(home.path(), "doctor")
        .env("NIRI_SOCKET", &path)
        .env("SWAYSOCK", &path)
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["compositor.config"], "ambiguous");
    assert!(!report.to_string().contains("private-marker"));
    assert_eq!(
        socket.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
#[ignore = "requires a sibling keyveild and systemd-analyze --user"]
fn portable_unit_passes_systemd_verification() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("keyveild.service");
    let unit = Command::new(env!("CARGO_BIN_EXE_keyveil"))
        .args(["export", "systemd"])
        .output()
        .unwrap();
    assert!(unit.status.success());
    fs::write(&path, unit.stdout).unwrap();
    assert!(
        Command::new("systemd-analyze")
            .args(["--user", "verify"])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn appimage_claude_hook_uses_the_persistent_cli_link() {
    use std::os::unix::fs::symlink;
    let home = tempfile::tempdir().unwrap();
    let image = home.path().join("Keyveil.AppImage");
    let link = home.path().join("keyveil");
    let settings = home.path().join(".claude/settings.json");
    fs::copy("/bin/sh", &image).unwrap();
    let agents = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_keyveil"))
            .env_clear()
            .env("HOME", home.path())
            .env("KEYVEIL_APPIMAGE", &image)
            .arg("agents")
            .args(args)
            .output()
            .unwrap()
            .status
    };
    let install = ["install", "claude", "--apply"];
    symlink(&image, &link).unwrap();
    assert!(agents(&install).success());
    let config: serde_json::Value = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
    assert_eq!(
        config["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
        format!(
            "APPIMAGE_EXTRACT_AND_RUN=1 {} pre-tool-use claude",
            link.display()
        )
    );
    assert!(agents(&["status"]).success());
    assert!(agents(&["uninstall", "claude", "--apply"]).success());
    let original = fs::read(&settings).unwrap();
    fs::remove_file(&link).unwrap();
    assert!(!agents(&install).success());
    symlink("/bin/sh", &link).unwrap();
    assert!(!agents(&install).success());
    assert_eq!(fs::read(settings).unwrap(), original);
}

#[test]
fn appimage_exports_only_persistent_links_to_the_same_image() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("Keyveil.AppImage");
    fs::copy("/bin/sh", &image).unwrap();
    for (kind, binary) in [("systemd", "keyveild"), ("git-signing", "keyveil-gpg")] {
        let helper = dir.path().join(binary);
        let export = || {
            Command::new(env!("CARGO_BIN_EXE_keyveil"))
                .env("KEYVEIL_APPIMAGE", &image)
                .args(["export", kind])
                .output()
                .unwrap()
        };
        symlink("/bin/sh", &helper).unwrap();
        assert!(!export().status.success());
        fs::remove_file(&helper).unwrap();
        symlink(&image, &helper).unwrap();
        if kind == "git-signing" {
            assert!(!export().status.success());
            symlink(&image, dir.path().join("keyveil-ssh-keygen")).unwrap();
        }
        let output = export();
        if kind == "git-signing" {
            let config = String::from_utf8_lossy(&output.stdout);
            assert!(config.contains("# Without FUSE, set APPIMAGE_EXTRACT_AND_RUN=1 in the environment that launches Git.\n"));
            assert!(config.contains("# Example: APPIMAGE_EXTRACT_AND_RUN=1 git commit -S\n"));
        }
        if kind == "systemd" {
            let service = String::from_utf8_lossy(&output.stdout);
            assert!(service.contains("Environment=APPIMAGE_EXTRACT_AND_RUN=1\n"));
            let reload = service
                .lines()
                .find(|line| line.starts_with("ExecReload="))
                .unwrap();
            assert!(reload.contains(" --setenv=APPIMAGE_EXTRACT_AND_RUN=1 "));
            assert!(reload.ends_with(&format!(
                " -- \"{}\" --restart-when-idle $MAINPID",
                helper.display()
            )));
        }
        assert!(output.status.success());
        assert!(
            String::from_utf8(output.stdout)
                .unwrap()
                .contains(helper.to_str().unwrap())
        );
    }
}
