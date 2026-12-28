use std::{
    io::Write,
    os::unix::net::UnixListener,
    process::{Command as Process, Stdio},
};

#[test]
fn desktop_credential_fill_cannot_trigger_a_private_dialog() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("keyveil")).unwrap();
    let socket = UnixListener::bind(dir.path().join("keyveil/daemon.sock")).unwrap();
    let mut git = Process::new(keyveil_core::host::Program::Git.path())
        .args(["credential", "fill"])
        .current_dir(dir.path())
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", dir.path())
        .env("XDG_RUNTIME_DIR", dir.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", env!("CARGO_BIN_EXE_keyveil-git-askpass"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    git.stdin
        .take()
        .unwrap()
        .write_all(b"protocol=https\nhost=example.invalid\nusername=test\n\n")
        .unwrap();
    socket.set_nonblocking(true).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while git.try_wait().unwrap().is_none() {
        if socket.accept().is_ok() {
            let _ = git.kill();
            let _ = git.wait();
            panic!("credential fill requested a display");
        }
        assert!(std::time::Instant::now() < end);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(socket.accept().is_err());
    let output = git.wait_with_output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}
