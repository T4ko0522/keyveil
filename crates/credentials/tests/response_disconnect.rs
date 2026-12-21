use keyveil_daemon::{Command, Event, read_frame};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::{
    io::{BufReader, Write},
    os::unix::net::UnixListener,
    process::{Command as Process, Stdio},
    time::Duration,
};

#[test]
fn closed_response_pipe_cancels_queued_input() {
    for program in [
        env!("CARGO_BIN_EXE_keyveil-ssh-askpass"),
        env!("CARGO_BIN_EXE_keyveil-git-askpass"),
        env!("CARGO_BIN_EXE_keyveil-sudo-askpass"),
        env!("CARGO_BIN_EXE_keyveil-pinentry"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("keyveil")).unwrap();
        let listener = UnixListener::bind(dir.path().join("keyveil/daemon.sock")).unwrap();
        let mut command = Process::new(program);
        command.env_clear();
        if program.ends_with("askpass") {
            command.arg("test");
        }
        if program.ends_with("git-askpass") || program.ends_with("sudo-askpass") {
            command.env("SSH_ASKPASS_PROMPT", "invalid");
        }
        let mut child = command
            .env("XDG_RUNTIME_DIR", dir.path())
            .env("XDG_CONFIG_HOME", dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        if program.ends_with("pinentry") {
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(b"GETPIN\n")
                .unwrap();
        }
        let timeout = Timespec {
            tv_sec: 5,
            tv_nsec: 0,
        };
        let mut fds = [PollFd::new(&listener, PollFlags::IN)];
        assert_eq!(poll(&mut fds, Some(&timeout)).unwrap(), 1);
        let mut peer = BufReader::new(listener.accept().unwrap().0);
        peer.get_ref()
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let request: Command = serde_json::from_slice(&read_frame(&mut peer).unwrap()).unwrap();
        assert!(matches!(request, Command::Request { .. }));
        drop(child.stdout.take());
        writeln!(
            peer.get_mut(),
            "{}",
            serde_json::to_string(&Event::Queued).unwrap()
        )
        .unwrap();
        let next = read_frame(&mut peer);
        drop(peer);
        let output = child.wait_with_output().unwrap();
        assert_eq!(next.unwrap_err().kind(), std::io::ErrorKind::UnexpectedEof);
        assert!(!output.status.success());
    }
}
