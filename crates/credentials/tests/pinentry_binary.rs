use std::{
    io::Write,
    process::{Command, Stdio},
};
#[test]
fn agent_setup_and_cancel_without_daemon() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_keyveil-pinentry"))
        .env("XDG_RUNTIME_DIR", dir.path())
        .env("XDG_CONFIG_HOME", dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"OPTION no-grab\nGETINFO pid\nSETKEYINFO --clear\nSETDESC Test\nGETPIN\nBYE\n")
        .unwrap();
    let pid = child.id();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout,format!("OK ready\nOK\nD {pid}\nOK\nERR 83886355 unknown command\nOK\nERR 83886179 canceled\nOK\n").as_bytes());
}
