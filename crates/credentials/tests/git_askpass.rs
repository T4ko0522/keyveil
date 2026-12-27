use keyveil_daemon::{Command, Event, Kind, read_frame};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::{
    io::{BufReader, Write},
    os::unix::net::UnixListener,
    process::{Command as Process, Stdio},
};

#[test]
fn git_https_credential_fill_stops_when_display_is_denied() {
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
    let timeout = Timespec {
        tv_sec: 5,
        tv_nsec: 0,
    };
    let mut fds = [PollFd::new(&socket, PollFlags::IN)];
    assert_eq!(poll(&mut fds, Some(&timeout)).unwrap(), 1);
    let mut peer = BufReader::new(socket.accept().unwrap().0);
    let frame = read_frame(&mut peer).unwrap();
    assert!(!String::from_utf8_lossy(&frame).contains("example.invalid"));
    let Command::Request {
        id,
        kind: Kind::Interaction,
        ..
    } = serde_json::from_slice(&frame).unwrap()
    else {
        panic!("expected a display request");
    };
    writeln!(
        peer.get_mut(),
        "{}",
        serde_json::to_string(&Event::Revoked { id }).unwrap()
    )
    .unwrap();
    drop(peer);
    let output = git.wait_with_output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}
