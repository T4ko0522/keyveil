// Exercise the real /proc and CLI boundaries with isolated, unprivileged harness processes.
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    process::{Command, Stdio},
};

#[test]
fn session_identity_reaches_history() {
    let exe = std::env::current_exe().unwrap();
    let name = exe.file_name().unwrap().to_str().unwrap();
    if !matches!(name, "pi" | "claude" | "opencode") {
        for harness in ["claude", "pi", "opencode"] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
            let child = root.join(harness);
            fs::copy(&exe, &child).unwrap();
            let output = Command::new(child)
                .current_dir(root)
                .env_clear()
                .env("HOME", root)
                .env("XDG_RUNTIME_DIR", root)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{harness}: {}",
                String::from_utf8_lossy(&output.stdout)
            );
        }
        return;
    }

    let cli = || Command::new(env!("CARGO_BIN_EXE_keyveil"));
    let mut cmd = cli();
    let (provider, model) = match name {
        "claude" => {
            for input in [
                r#"{"hook_event_name":"SessionStart","session_id":"private-id","model":"sonnet"}"#,
                r#"{"hook_event_name":"PostModelSwitch","session_id":"private-id","to_model":"claude-opus-4-6"}"#,
            ] {
                let mut hook = cli()
                    .arg("claude-hook")
                    .stdin(Stdio::piped())
                    .spawn()
                    .unwrap();
                hook.stdin
                    .take()
                    .unwrap()
                    .write_all(input.as_bytes())
                    .unwrap();
                assert!(hook.wait().unwrap().success());
            }
            cmd.env("CLAUDE_CODE_SESSION_ID", "private-id");
            ("anthropic", "claude-opus-4-6")
        }
        "opencode" => {
            cmd.env("OPENCODE_SESSION_ID", "private-id")
                .env("KEYVEIL_OPENCODE_SESSION", "private-id")
                .env("KEYVEIL_OPENCODE_CALL", "private-call")
                .env("KEYVEIL_OPENCODE_PROVIDER", "opencode")
                .env("KEYVEIL_OPENCODE_MODEL", "gpt-5.4-mini");
            ("opencode", "gpt-5.4-mini")
        }
        _ => {
            fs::create_dir(".pi").unwrap();
            fs::write(".pi/settings.json", "{").unwrap();
            cmd.env("PI_SESSION_ID", "private-id")
                .env("PI_PROVIDER", "openrouter")
                .env("PI_MODEL", "anthropic/claude-sonnet-4-6");
            ("openrouter", "anthropic/claude-sonnet-4-6")
        }
    };
    let output = cmd
        .args(["sudo", "--impact", "test", "--", "/bin/true"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let audit = fs::read_to_string(".local/state/keyveil/audit.jsonl").unwrap();
    assert!(!audit.contains("private-"));
    assert_eq!(audit.lines().count(), 2);
    for line in audit.lines() {
        let record: serde_json::Value = serde_json::from_str(line).unwrap();
        let identity = &record["identity"];
        assert_eq!(identity["harness"]["value"], name);
        assert_eq!(identity["provider"]["value"], provider);
        assert_eq!(identity["model"]["value"], model);
        assert_eq!(identity["model"]["source"], "Inferred");
    }
}
