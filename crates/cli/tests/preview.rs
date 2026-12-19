#[test]
fn preview_draws_a_plan_without_a_daemon_or_history() {
    let root = tempfile::tempdir().unwrap();
    let snap = root.path().join("plan.png");
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_keyveil"))
        .env_clear()
        .env("HOME", root.path())
        .args(["preview", "--scene", "plan", "--at", "1", "--snap"])
        .arg(&snap)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{:?}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(std::fs::read(snap).unwrap().starts_with(b"\x89PNG"));
    assert!(!root.path().join(".local/state").exists());
}
