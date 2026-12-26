use std::{
    fs,
    io::Write,
    os::unix::fs::{MetadataExt, symlink},
    path::Path,
    process::{Command, Stdio},
};

const CLI: &str = env!("CARGO_BIN_EXE_keyveil");
const HARNESSES: [(&str, &str); 4] = [
    ("claude", ".claude/settings.json"),
    ("codex", ".codex/hooks.json"),
    (
        "opencode",
        ".config/opencode/plugins/keyveil-pre-tool-use.js",
    ),
    ("pi", ".pi/agent/extensions/keyveil-pre-tool-use.js"),
];

fn place_cli(path: &Path) {
    fs::hard_link(CLI, path)
        .or_else(|_| fs::copy(CLI, path).map(|_| ()))
        .unwrap();
}

fn agents(executable: impl AsRef<Path>, home: &Path) -> Command {
    let mut cmd = Command::new(executable.as_ref());
    cmd.env_clear().env("HOME", home).arg("agents");
    cmd
}

#[test]
fn status_reports_invalid_directories_and_continues_with_other_harnesses() {
    let home = tempfile::tempdir().unwrap();
    let output = agents(CLI, home.path())
        .arg("status")
        .env("CODEX_HOME", "relative")
        .output()
        .unwrap();
    let states = String::from_utf8_lossy(&output.stdout);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(
        states.contains("Claude Code") && states.contains("OpenCode") && states.contains("Pi ·"),
        "{output:?}"
    );
    assert!(
        errors.contains("Codex") && errors.contains("絶対パス"),
        "{output:?}"
    );
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn reinstall_after_only_the_marker_was_published_actually_installs_the_hook() {
    for (name, file) in HARNESSES {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(file);
        let marker = path.with_file_name(".keyveil-pre-tool-use");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&marker, "/old/keyveil").unwrap();
        let run = |args: &[&str]| agents(CLI, home.path()).args(args).output().unwrap();
        let status = run(&["status"]);
        assert_eq!(status.status.code(), Some(1), "{name}: {status:?}");
        assert!(run(&["install", name]).status.success());
        assert!(!path.exists());
        assert_eq!(fs::read_to_string(&marker).unwrap(), "/old/keyveil");
        let output = run(&["install", name, "--apply"]);
        assert!(output.status.success(), "{name}: {output:?}");
        assert!(path.is_file(), "{name}: {output:?}");
        assert!(fs::read_to_string(&path).unwrap().contains(CLI));
        assert_eq!(fs::read_to_string(&marker).unwrap(), CLI);
    }
}

#[test]
fn a_stale_marker_backup_never_authorizes_removing_a_recreated_user_hook() {
    for (name, file) in HARNESSES {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(file);
        let marker = path.with_file_name(".keyveil-pre-tool-use");
        let stale = path.with_file_name(".keyveil-.keyveil-pre-tool-use-12345");
        let run = |verb: &str| {
            agents(CLI, home.path())
                .args([verb, name, "--apply"])
                .output()
                .unwrap()
        };
        assert!(run("install").status.success());
        let contents = fs::read(&path).unwrap();
        fs::rename(&marker, &stale).unwrap();
        fs::remove_file(&path).unwrap();
        fs::write(&path, &contents).unwrap();
        assert!(!run("uninstall").status.success(), "{name}");
        assert_eq!(fs::read(&path).unwrap(), contents);
        assert!(!marker.exists());
        assert!(stale.exists());
    }
}

#[test]
fn interrupted_update_or_removal_uses_the_current_transaction_even_with_older_backups() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old-keyveil");
    place_cli(&old);
    for (name, file) in HARNESSES {
        for interrupted in ["install", "uninstall"] {
            for retry in ["install", "uninstall"] {
                let home = tempfile::tempdir().unwrap();
                let path = home.path().join(file);
                let marker = path.with_file_name(".keyveil-pre-tool-use");
                let backup = path.with_file_name(".keyveil-.keyveil-pre-tool-use-12345");
                let run = |exe: &Path, args: &[&str]| {
                    agents(exe, home.path()).args(args).output().unwrap()
                };
                assert!(run(&old, &["install", name, "--apply"]).status.success());
                let prior = fs::read(&path).unwrap();
                // Simulate A -> B completing with a stale backup, then stop
                // during B -> C (or removal) before publishing the registration.
                let stale = path.with_file_name(".keyveil-.keyveil-pre-tool-use-12344");
                fs::write(&stale, "/obsolete/keyveil").unwrap();
                fs::rename(&marker, &backup).unwrap();
                let next = (interrupted == "install").then_some(CLI);
                let revision = |file: &Path| {
                    let m = fs::metadata(file).unwrap();
                    serde_json::json!({"dev":m.dev(), "ino":m.ino(), "mtime":m.mtime(), "nsec":m.mtime_nsec()})
                };
                let staged = home.path().join("staged");
                let after = (next.is_some() || file.ends_with(".json")).then(|| {
                    fs::write(&staged, b"staged").unwrap();
                    revision(&staged)
                });
                let pending = serde_json::json!({
                    "previous":old, "before":revision(&path), "next":next, "after":after,
                })
                .to_string();
                fs::write(&marker, &pending).unwrap();
                let cli = Path::new(CLI);
                let _ = run(cli, &["status"]);
                let preview = run(cli, &[retry, name]);
                assert!(
                    preview.status.success(),
                    "{name} {interrupted} {retry}: {preview:?}"
                );
                assert_eq!(fs::read(&path).unwrap(), prior);
                assert_eq!(fs::read_to_string(&marker).unwrap(), pending);
                assert!(backup.exists());
                let result = run(cli, &[retry, name, "--apply"]);
                assert!(
                    result.status.success(),
                    "{name} {interrupted} {retry}: {result:?}"
                );
                assert_eq!(fs::read_to_string(&stale).unwrap(), "/obsolete/keyveil");
                assert!(backup.exists());
                if retry == "install" {
                    assert_eq!(fs::read_to_string(&marker).unwrap(), CLI);
                    assert!(fs::read_to_string(&path).unwrap().contains(CLI));
                } else {
                    assert!(!marker.exists());
                    if file.ends_with(".json") {
                        assert_eq!(fs::read_to_string(&path).unwrap().trim(), "{}");
                    } else {
                        assert!(!path.exists());
                    }
                }
            }
        }
    }
}

#[test]
fn reinstall_previews_and_updates_only_the_recorded_registration() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old-keyveil");
    let new = dir.path().join("new-keyveil");
    place_cli(&old);
    for (name, file) in HARNESSES {
        let home = tempfile::tempdir().unwrap();
        let run = |exe: &Path, args: &[&str]| agents(exe, home.path()).args(args).output().unwrap();
        let install = ["install", name, "--apply"];
        let path = home.path().join(file);
        let marker = path.with_file_name(".keyveil-pre-tool-use");
        let user = serde_json::json!({"model":"user","hooks":{"PreToolUse":[{"hooks":[{"command":"user-hook"}]}]}});
        if file.ends_with(".json") {
            fs::create_dir(path.parent().unwrap()).unwrap();
            fs::write(&path, user.to_string()).unwrap();
        }
        assert!(run(&old, &install).status.success());
        let prior = fs::read_to_string(&path).unwrap();
        assert!(prior.contains("old-keyveil"));
        fs::rename(&old, &new).unwrap();
        let preview = run(&new, &["install", name]);
        assert!(preview.status.success(), "{name}: {preview:?}");
        assert!(String::from_utf8_lossy(&preview.stdout).contains("更新"));
        let stale = run(&new, &["status"]);
        assert_eq!(stale.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&stale.stdout)
                .contains(&format!("agents install {name} --apply"))
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), prior);
        assert_eq!(fs::read_to_string(&marker).unwrap(), old.to_str().unwrap());

        let edited = prior.replace("old-keyveil", "user-keyveil");
        fs::write(&path, &edited).unwrap();
        assert!(!run(&new, &install).status.success());
        assert_eq!(fs::read_to_string(&path).unwrap(), edited);
        assert_eq!(fs::read_to_string(&marker).unwrap(), old.to_str().unwrap());
        fs::write(&path, &prior).unwrap();

        for _ in 0..2 {
            assert!(run(&new, &install).status.success());
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                prior.replace("old-keyveil", "new-keyveil")
            );
            assert_eq!(fs::read_to_string(&marker).unwrap(), new.to_str().unwrap());
        }
        assert!(run(&new, &["status"]).status.success());
        assert!(run(&new, &["uninstall", name, "--apply"]).status.success());
        assert!(!marker.exists());
        if file.ends_with(".json") {
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&fs::read(path).unwrap()).unwrap(),
                user
            );
        } else {
            assert!(!path.exists());
        }
        fs::rename(&new, &old).unwrap();
    }
}

#[test]
fn appimage_paths_are_preserved_for_all_harnesses() {
    for directory in [
        "simple-path_1.0+test",
        "空白 の配置先",
        "stdio: path",
        "quotes'\"back\\slash",
        "$(touch injected);`touch injected`&|<>*?()[]{}!#$~",
        "line\u{2028}paragraph\u{2029}separator",
    ] {
        let home = tempfile::tempdir().unwrap();
        let install_dir = home.path().join(directory);
        fs::create_dir(&install_dir).unwrap();
        let image = install_dir.join("Keyveil.AppImage");
        let link = install_dir.join("keyveil");
        place_cli(&image);
        symlink(&image, &link).unwrap();
        let run = |args: &[&str]| {
            agents(CLI, home.path())
                .env("KEYVEIL_APPIMAGE", &image)
                .args(args)
                .output()
                .unwrap()
        };

        for (harness, config) in HARNESSES {
            let output = run(&["install", harness, "--apply"]);
            assert!(
                output.status.success(),
                "{harness}: {directory:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let source = fs::read_to_string(home.path().join(config)).unwrap();
            if matches!(harness, "claude" | "codex") {
                let config: serde_json::Value = serde_json::from_str(&source).unwrap();
                let command = config["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
                    .as_str()
                    .unwrap();
                if directory == "simple-path_1.0+test" {
                    assert_eq!(
                        command,
                        format!(
                            "APPIMAGE_EXTRACT_AND_RUN=1 {} pre-tool-use {harness}",
                            link.display()
                        )
                    );
                }
                let mut child = Command::new("/bin/sh")
                    .arg("-c")
                    .arg(command)
                    .env_clear()
                    .env("HOME", home.path())
                    .current_dir(home.path())
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap();
                child.stdin.take().unwrap().write_all(br#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"sudo id"}}"#).unwrap();
                let output = child.wait_with_output().unwrap();
                assert_eq!(output.status.code(), Some(2));
                assert!(output.stdout.is_empty());
                assert!(
                    String::from_utf8_lossy(&output.stderr)
                        .contains("管理操作は keyveil sudo --impact")
                );
            } else {
                let literal = source
                    .lines()
                    .find_map(|line| line.strip_prefix("const executable = "))
                    .unwrap();
                let executable: String = serde_json::from_str(literal).unwrap();
                assert_eq!(executable, link.to_str().unwrap());
                assert!(
                    source.contains("env: { ...process.env, APPIMAGE_EXTRACT_AND_RUN: \"1\" }")
                );
                assert!(!literal.contains(['\u{2028}', '\u{2029}']));
                if directory == "simple-path_1.0+test" {
                    let template = if harness == "pi" {
                        include_str!("../../../integrations/pi/pre-tool-use.js")
                    } else {
                        include_str!("../../../integrations/opencode/pre-tool-use.js")
                    };
                    assert_eq!(
                        source,
                        template
                            .replace("__KEYVEIL_EXECUTABLE__", link.to_str().unwrap())
                            .replace(
                                "stdio:",
                                "env: { ...process.env, APPIMAGE_EXTRACT_AND_RUN: \"1\" }, stdio:"
                            )
                    );
                }
            }
            assert!(!home.path().join("injected").exists());
            assert!(run(&["status"]).status.success());
            assert!(run(&["uninstall", harness, "--apply"]).status.success());
        }
    }
}

#[test]
fn appimage_reinstall_migrates_the_recorded_launch_mode_at_the_same_link() {
    for (harness, config) in HARNESSES {
        let home = tempfile::tempdir().unwrap();
        let image = home.path().join("Keyveil.AppImage");
        let link = home.path().join("keyveil");
        place_cli(&image);
        symlink(&image, &link).unwrap();
        let path = home.path().join(config);
        let marker = path.with_file_name(".keyveil-pre-tool-use");
        // The extract variable alone does not identify an AppImage invocation.
        let native = agents(CLI, home.path())
            .env("APPIMAGE_EXTRACT_AND_RUN", "1")
            .args(["install", harness, "--apply"])
            .output()
            .unwrap();
        assert!(native.status.success(), "{native:?}");
        let old = fs::read_to_string(&path)
            .unwrap()
            .replace(CLI, link.to_str().unwrap());
        assert!(!old.contains("APPIMAGE_EXTRACT_AND_RUN"));
        fs::write(&path, &old).unwrap();
        fs::write(&marker, link.to_str().unwrap()).unwrap();
        let run = |args: &[&str]| {
            agents(CLI, home.path())
                .env("KEYVEIL_APPIMAGE", &image)
                .args(args)
                .output()
                .unwrap()
        };
        let status = run(&["status"]);
        assert_eq!(status.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&status.stdout)
                .contains(&format!("agents install {harness} --apply"))
        );
        let preview = run(&["install", harness]);
        assert!(preview.status.success(), "{harness}: {preview:?}");
        assert!(String::from_utf8_lossy(&preview.stdout).contains("更新"));
        assert_eq!(fs::read_to_string(&path).unwrap(), old);
        assert_eq!(fs::read_to_string(&marker).unwrap(), link.to_str().unwrap());
        for _ in 0..2 {
            let installed = run(&["install", harness, "--apply"]);
            assert!(installed.status.success(), "{harness}: {installed:?}");
            assert!(
                fs::read_to_string(&path)
                    .unwrap()
                    .contains("APPIMAGE_EXTRACT_AND_RUN")
            );
            assert!(run(&["status"]).status.success());
        }
        let record = fs::read_to_string(&marker).unwrap();
        let updated = fs::read_to_string(&path).unwrap();
        // A path-only owner cannot authorize the new mode, or vice versa.
        for (contents, owner) in [(&updated, link.to_str().unwrap()), (&old, record.as_str())] {
            fs::write(&path, contents).unwrap();
            fs::write(&marker, owner).unwrap();
            for verb in ["install", "uninstall"] {
                assert!(!run(&[verb, harness, "--apply"]).status.success());
                assert_eq!(fs::read_to_string(&path).unwrap(), *contents);
                assert_eq!(fs::read_to_string(&marker).unwrap(), owner);
            }
        }
        fs::write(&path, &updated).unwrap();
        fs::write(&marker, &record).unwrap();
        assert!(run(&["uninstall", harness, "--apply"]).status.success());
        assert!(!marker.exists());
        // Removal of a legacy path-only registration is still exact and supported.
        fs::write(&path, &old).unwrap();
        fs::write(&marker, link.to_str().unwrap()).unwrap();
        assert!(run(&["uninstall", harness, "--apply"]).status.success());
        assert!(!marker.exists());
    }
}
