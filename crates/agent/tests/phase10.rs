//! Isolated process contracts: no harness credentials or elevated commands.
use std::{
    io::Write,
    process::{Command, Stdio},
};

#[test]
#[ignore = "subprocess entry point for the Phase 10 process tests"]
fn process_entry() {
    let code = match std::env::var("KEYVEIL_PHASE10_MODE").unwrap().as_str() {
        "hook" => keyveil_agent::pre_tool::run("claude"),
        "install" => keyveil_agent::setup::run(
            &["install".into(), "claude".into(), "--apply".into()],
            &keyveil_agent::setup::Launcher::Native(std::env::current_exe().unwrap()),
        )
        .unwrap(),
        "install-codex" | "uninstall-codex" | "install-opencode" | "uninstall-opencode"
        | "install-pi" | "uninstall-pi" => keyveil_agent::setup::run(
            &[
                if std::env::var("KEYVEIL_PHASE10_MODE")
                    .unwrap()
                    .starts_with("install-")
                {
                    "install".into()
                } else {
                    "uninstall".into()
                },
                std::env::var("KEYVEIL_PHASE10_MODE")
                    .unwrap()
                    .split_once('-')
                    .unwrap()
                    .1
                    .into(),
                "--apply".into(),
            ],
            &keyveil_agent::setup::Launcher::Native(std::env::current_exe().unwrap()),
        )
        .unwrap(),
        _ => panic!("unknown probe"),
    };
    std::process::exit(i32::from(code));
}

#[test]
fn pi_extension_install_and_removal_preserve_user_settings() {
    let home = tempfile::tempdir().unwrap();
    let agent = home.path().join(".pi/agent");
    std::fs::create_dir_all(&agent).unwrap();
    let settings = agent.join("settings.json");
    std::fs::write(&settings, b"{\"theme\":\"dark\"}").unwrap();
    assert!(
        isolated("install-pi", home.path())
            .output()
            .unwrap()
            .status
            .success()
    );
    let extension = agent.join("extensions/keyveil-pre-tool-use.js");
    assert!(extension.is_file());
    assert!(
        isolated("uninstall-pi", home.path())
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(!extension.exists());
    assert_eq!(std::fs::read(settings).unwrap(), b"{\"theme\":\"dark\"}");
}

#[test]
fn pi_uses_an_absolute_agent_directory_without_home() {
    let home = tempfile::tempdir().unwrap();
    let agent = home.path().join("selected-agent");
    let output = isolated("install-pi", home.path())
        .env_remove("HOME")
        .env("PI_CODING_AGENT_DIR", &agent)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(agent.join("extensions/keyveil-pre-tool-use.js").is_file());
    let output = isolated("install-pi", home.path())
        .env("PI_CODING_AGENT_DIR", "relative-agent")
        .output()
        .unwrap();
    assert!(!output.status.success());
}

#[test]
fn opencode_install_and_removal_preserve_the_identity_plugin_and_user_config() {
    let home = tempfile::tempdir().unwrap();
    let plugins = home.path().join(".config/opencode/plugins");
    std::fs::create_dir_all(&plugins).unwrap();
    let identity = plugins.join("keyveil.js");
    let source = include_bytes!("../../../integrations/opencode/keyveil.js");
    std::fs::write(&identity, source).unwrap();
    let config = home.path().join(".config/opencode/opencode.json");
    std::fs::write(&config, b"{\"permission\":{\"*\":\"deny\"}}").unwrap();
    let output = isolated("install-opencode", home.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let plugin = plugins.join("keyveil-pre-tool-use.js");
    assert!(
        std::fs::read_to_string(&plugin)
            .unwrap()
            .contains("pre-tool-use")
    );
    let installed = std::fs::read(&plugin).unwrap();
    let output = isolated("install-opencode", home.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(std::fs::read(&plugin).unwrap(), installed);
    let output = isolated("uninstall-opencode", home.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(!plugin.exists());
    assert_eq!(std::fs::read(identity).unwrap(), source);
    assert_eq!(
        std::fs::read(config).unwrap(),
        b"{\"permission\":{\"*\":\"deny\"}}"
    );
}

#[test]
fn opencode_uses_xdg_config_without_requiring_home() {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("selected-config");
    let output = isolated("install-opencode", home.path())
        .env_remove("HOME")
        .env("XDG_CONFIG_HOME", &config)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(
        config
            .join("opencode/plugins/keyveil-pre-tool-use.js")
            .is_file()
    );
    assert!(!home.path().join(".config").exists());
}

#[test]
fn codex_install_and_removal_preserve_user_hooks_and_config() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".codex");
    std::fs::create_dir(&dir).unwrap();
    let config = dir.join("config.toml");
    let original = b"model = 'fixture'\n[features]\nhooks = true\n";
    std::fs::write(&config, original).unwrap();
    let hooks = dir.join("hooks.json");
    let user = serde_json::json!({"description":"user", "hooks":{"PreToolUse":[{"matcher":"Write","hooks":[{"type":"command","command":"user-check"}]}]}});
    std::fs::write(&hooks, user.to_string()).unwrap();
    let output = isolated("install-codex", home.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let installed: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&hooks).unwrap()).unwrap();
    assert_eq!(
        installed["hooks"]["PreToolUse"].as_array().unwrap().len(),
        2
    );
    assert!(
        installed["hooks"]["PreToolUse"][1]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .ends_with(" pre-tool-use codex")
    );
    let output = isolated("install-codex", home.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(std::fs::read(&config).unwrap(), original);
    let output = isolated("uninstall-codex", home.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(hooks).unwrap()).unwrap(),
        user
    );
    assert_eq!(std::fs::read(config).unwrap(), original);
}

#[test]
fn codex_home_selects_only_an_absolute_configuration_directory() {
    let home = tempfile::tempdir().unwrap();
    let selected = home.path().join("selected-codex");
    let output = isolated("install-codex", home.path())
        .env("CODEX_HOME", &selected)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(selected.join("hooks.json").is_file());
    assert!(!home.path().join(".codex").exists());
    let before = std::fs::read(selected.join("hooks.json")).unwrap();
    let output = isolated("install-codex", home.path())
        .env("CODEX_HOME", "relative-codex")
        .output()
        .unwrap();
    assert_ne!(output.status.code(), Some(0));
    assert_eq!(std::fs::read(selected.join("hooks.json")).unwrap(), before);
}

fn isolated(mode: &str, home: &std::path::Path) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .env_clear()
        .env("HOME", home)
        .env("KEYVEIL_PHASE10_MODE", mode)
        .args(["--exact", "process_entry", "--ignored", "--nocapture"]);
    command
}

#[test]
fn saving_settings_during_registration_preserves_the_concurrent_edit() {
    use std::fs;

    for (install, file) in [
        ("install", ".claude/settings.json"),
        ("install-codex", ".codex/hooks.json"),
    ] {
        let home = tempfile::tempdir().unwrap();
        let settings = home.path().join(file);
        let marker = settings.with_file_name(".keyveil-pre-tool-use");
        let edit = home.path().join("edit.json");
        fs::create_dir(settings.parent().unwrap()).unwrap();
        fs::write(&settings, br#"{"model":"old"}"#).unwrap();
        fs::write(&edit, br#"{"model":"new"}"#).unwrap();
        let mut child = isolated(install, home.path())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        while !marker.try_exists().unwrap() {
            if child.try_wait().unwrap().is_some() {
                assert!(marker.exists(), "{:?}", child.wait_with_output().unwrap());
                break;
            }
        }
        fs::rename(edit, &settings).unwrap();
        let output = child.wait_with_output().unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(settings).unwrap()).unwrap();
        assert_eq!(saved["model"], "new", "{file}: {output:?}");
        if !output.status.success() {
            assert_eq!(output.status.code(), Some(1), "{output:?}");
            assert!(!marker.exists());
        }
    }
}

#[test]
fn hook_process_denies_or_abstains_without_emitting_permission() {
    let home = tempfile::tempdir().unwrap();
    let request = |cmd: &str| {
        serde_json::json!({"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":cmd}}).to_string().into_bytes()
    };
    for (input, code) in [
        (request("sudo id"), 2),
        (request("\"/usr/bin/sudo\" id"), 2),
        (request("'/usr/bin/pkexec' /bin/id"), 2),
        (request("\t'sudo' id"), 2),
        (request("\"pkexec\" /bin/id"), 2),
        (request("su'do' id"), 2),
        (request("\"/usr/bin/\"su'do' id"), 2),
        (request("sudo echo '$HOME'"), 2),
        (request("sudo echo '`id` $(id) \\ *?[]{} #;|&<>()'"), 2),
        (request("sudo echo \"*?[]{} #;|&<>() ~\""), 2),
        (request("sudo echo '~'"), 2),
        (request("'/tmp/$HOME/sudo' id"), 2),
        (request("'/tmp/some dir/sudo' id"), 2),
        (request("/usr/bin/pkexec /bin/id"), 2),
        (request("keyveil sudo --impact test -- /bin/id"), 0),
        (request("'keyveil' sudo --impact test -- /bin/id"), 0),
        (request("'echo' sudo"), 0),
        (request("'./sudo' id"), 0),
        (request("'/usr/bin/sudo-other' id"), 0),
        (request("'sudo id'"), 0),
        (request("'' sudo id"), 0),
        (request("sudo echo $HOME"), 0),
        (request("sudo echo \"$HOME\""), 0),
        (request("sudo echo \"$(id)\""), 0),
        (request("sudo echo \"`id`\""), 0),
        (request("\"$HOME/sudo\" id"), 0),
        (request("sudo echo \\x"), 0),
        (request("sudo echo \"\\x\""), 0),
        (request("sudo echo *.txt"), 0),
        (request("sudo echo 'unterminated"), 0),
        (request("sudo echo \"unterminated"), 0),
        (request("sudo echo '$HOME\n'"), 0),
        (request("sudo id\nwhoami"), 0),
        (request("sudo id && echo done"), 0),
        (request("sudo id; echo done"), 0),
        (request("sudo id > output"), 0),
        (b"{broken".to_vec(), 0),
        (vec![b' '; 128 * 1024 + 1], 0),
    ] {
        let mut child = isolated("hook", home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(&input).unwrap();
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(code), "input: {input:?}");
        assert!(!String::from_utf8_lossy(&output.stdout).contains("permissionDecision"));
        if code == 2 {
            assert!(String::from_utf8_lossy(&output.stderr).contains("keyveil sudo --impact"));
        } else {
            assert!(output.stderr.is_empty());
        }
    }
}

#[test]
fn install_refuses_declarative_symlink_without_modifying_its_target() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".claude");
    std::fs::create_dir(&dir).unwrap();
    let source = home.path().join("declarative.json");
    std::fs::write(&source, b"{\"permissions\":{\"deny\":[\"Bash(id)\"]}}").unwrap();
    let original = std::fs::read(&source).unwrap();
    let settings = dir.join("settings.json");
    std::os::unix::fs::symlink(&source, &settings).unwrap();
    let output = isolated("install", home.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(settings.is_symlink());
    assert_eq!(std::fs::read(source).unwrap(), original);
    assert!(!dir.join(".keyveil-pre-tool-use").exists());
}
