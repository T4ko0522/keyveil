use keyveil_credentials::{askpass, display::RuneUi, pinentry};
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
    const SOURCE: &str = "KEYVEIL_TEST_RESPONSE_SOURCE";
    if let Ok(source) = std::env::var(SOURCE) {
        // Exercise the public input API after the adapter's caller checks.
        let mut ui = RuneUi::load().unwrap();
        let cancelled = match source.as_str() {
            "ssh" => ui.askpass_input(askpass::Source::Ssh, "test").is_none(),
            "git" => ui.askpass_input(askpass::Source::Git, "test").is_none(),
            "sudo" => ui.askpass_input(askpass::Source::Sudo, "test").is_none(),
            "pinentry" => pinentry::Ui::input(&mut ui, pinentry::Prompt::default()).is_none(),
            _ => panic!("unknown input source"),
        };
        // The response pipe is intentionally closed, including libtest output.
        std::process::exit(if cancelled { 0 } else { 1 });
    }
    for source in ["ssh", "git", "sudo", "pinentry"] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("keyveil")).unwrap();
        let listener = UnixListener::bind(dir.path().join("keyveil/daemon.sock")).unwrap();
        let mut child = Process::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "closed_response_pipe_cancels_queued_input",
                "--nocapture",
            ])
            .env_clear()
            .env(SOURCE, source)
            .env("XDG_RUNTIME_DIR", dir.path())
            .env("XDG_CONFIG_HOME", dir.path())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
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
        assert!(output.status.success());
    }
}
