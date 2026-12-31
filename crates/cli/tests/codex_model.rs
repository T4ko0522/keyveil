//! An isolated Codex stand-in runs the real hook and CLI, without a display or sudo.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    process::{Command, Stdio},
};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_keyveil"))
}

fn configure(enabled: bool) {
    fs::write(
        ".config/keyveil/config.toml",
        format!("[agent_sudo]\ncodex_tool_model = {enabled}\n"),
    )
    .unwrap();
}

fn notify(session: &str, agent: Option<&str>, call: &str, model: &str) {
    let input = json!({
        "hook_event_name":"PreToolUse", "tool_name":"Bash",
        "tool_input":{"command":"keyveil sudo --impact private-impact -- /bin/true"},
        "session_id": session, "agent_id": agent, "tool_use_id": call, "model": model,
    });
    let mut hook = cli()
        .args(["pre-tool-use", "codex"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    hook.stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    let result = hook.wait_with_output().unwrap();
    assert!(result.status.success());
    assert!(result.stdout.is_empty() && result.stderr.is_empty());
}

fn identity(session: &str, thread: &str, call: &str) -> Value {
    let output = cli()
        .args([
            "sudo",
            "--impact",
            "test",
            "--model",
            "claimed",
            "--",
            "/bin/true",
        ])
        .env("CODEX_SESSION_ID", session)
        .env("CODEX_THREAD_ID", thread)
        .env("CODEX_TOOL_CALL_ID", call)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let audit = ".local/state/keyveil/audit.jsonl";
    let text = fs::read_to_string(audit).unwrap();
    fs::remove_file(audit).unwrap();
    assert!(!text.contains("private-"));
    let records: Vec<Value> = text
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["identity"], records[1]["identity"]);
    records[0]["identity"].clone()
}

#[test]
fn codex_shell_model_requires_opt_in_and_a_matching_call() {
    let exe = std::env::current_exe().unwrap();
    if exe.file_name().unwrap() != "codex" {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let runtime = root.join("runtime");
        fs::create_dir(&runtime).unwrap();
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
        let codex = root.join("codex");
        fs::copy(exe, &codex).unwrap();
        let output = Command::new(codex)
            .current_dir(root)
            .env_clear()
            .env("HOME", root)
            .env("XDG_RUNTIME_DIR", runtime)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        return;
    }

    fs::create_dir_all(".config/keyveil").unwrap();
    fs::create_dir(".codex").unwrap();
    fs::write(".codex/config.toml", "model='gpt-5'").unwrap();

    check_opt_in();
    configure(true);
    check_concurrent_threads();
    check_unavailable_selection();
}

fn check_opt_in() {
    let current = || identity("private-thread", "private-thread", "private-call");
    notify("private-thread", None, "private-call", "gpt-5.5");
    assert_eq!(fs::read_dir("runtime").unwrap().count(), 0);
    assert_eq!(current()["model_origin"], "Launch");

    configure(true);
    notify("private-thread", None, "private-call", "gpt-5.5");
    let id = current();
    assert_eq!(id["model"]["value"], "gpt-5.5");
    assert_eq!(id["model"]["source"], "Inferred");
    assert_eq!(id["model"]["claim"], "claimed");
    assert_eq!(id["model_origin"], "ToolCall");
    assert_eq!(id["provider"]["value"], "openai");

    let other = identity("private-thread", "private-thread", "other-call");
    assert_eq!(other["model"]["value"], "gpt-5");
    assert_eq!(other["model_origin"], "Launch");

    configure(false);
    let id = current();
    assert_eq!(id["model"]["value"], "gpt-5");
    assert_eq!(id["model_origin"], "Launch");
}

fn check_concurrent_threads() {
    // The parent and its two agents share the root session. Reuse a call ID to
    // make sure neither the session nor the call ID alone selects a model.
    std::thread::scope(|scope| {
        for (thread, model) in [("private-a", "gpt-5.4"), ("private-b", "gpt-5.5")] {
            scope.spawn(move || notify("private-root", Some(thread), "private-call", model));
        }
    });
    notify(
        "private-root",
        Some("private-a"),
        "new-call",
        "gpt-6.3-astra",
    );
    for (session, thread, call, model) in [
        ("private-root", "private-a", "private-call", "gpt-5.4"),
        ("private-root", "private-b", "private-call", "gpt-5.5"),
        ("private-root", "private-a", "new-call", "gpt-6.3-astra"),
        ("private-root", "private-root", "private-call", "gpt-5"),
        ("other-root", "private-b", "private-call", "gpt-5"),
    ] {
        assert_eq!(identity(session, thread, call)["model"]["value"], model);
    }
}

fn check_unavailable_selection() {
    let current = || identity("private-thread", "private-thread", "private-call");
    notify("private-thread", None, "private-call", "private-model");
    assert_eq!(current()["model_origin"], "Launch");
    let path = std::path::Path::new("runtime/keyveil-codex-models.json");
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(!fs::read_to_string(path).unwrap().contains("private-"));

    notify("private-thread", None, "private-call", "gpt-5.5");
    fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(current()["model_origin"], "Launch");
    fs::remove_file(path).unwrap();
    std::os::unix::fs::symlink("../.codex/config.toml", path).unwrap();
    notify("private-thread", None, "private-call", "gpt-5.5");
    assert_eq!(current()["model"]["value"], "gpt-5");
}
