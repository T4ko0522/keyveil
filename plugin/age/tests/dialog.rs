use std::process::{Command, Stdio};

#[test]
fn a_standalone_invocation_cannot_request_a_dialog() {
    let dir = tempfile::tempdir().unwrap();
    for operation in ["pin", "touch", "other"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_keyveil-plugin-age"))
            .arg(operation)
            .env("XDG_RUNTIME_DIR", dir.path())
            .env("XDG_CONFIG_HOME", dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Keep both pipes live so a hangup cannot mask a bad caller check.
        let _client = child.stdin.take().unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty() && output.stderr.is_empty());
    }
}
