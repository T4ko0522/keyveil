use std::{
    os::unix::fs::PermissionsExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
fn user_scope_is_rejected_without_authenticating_an_issuer() {
    reject_user_scope(&["--user".into()]);
}

#[test]
fn private_user_prompt_cannot_bypass_scope_rejection() {
    reject_user_scope(&[
        "--user".into(),
        "--prompt".into(),
        std::process::id().to_string(),
    ]);
}

fn reject_user_scope(args: &[String]) {
    let root = tempfile::tempdir().unwrap();
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_keyveil-systemd-agent"))
        .args(args)
        .env("XDG_RUNTIME_DIR", root.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_millis(500);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("unauthenticated user scope was accepted");
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(!status.success());
    assert!(!root.path().join("systemd").exists());
}
