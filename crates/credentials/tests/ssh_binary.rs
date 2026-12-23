use std::process::{Command, Output};

fn invoke(args: &[&str], mode: Option<&std::ffi::OsStr>) -> Output {
    let runtime = tempfile::tempdir().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_keyveil-ssh-askpass"));
    command
        .env_clear()
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env("XDG_CONFIG_HOME", runtime.path())
        .args(args);
    if let Some(mode) = mode {
        command.env("SSH_ASKPASS_PROMPT", mode);
    }
    command.output().unwrap()
}

#[test]
fn invalid_arguments_fail_without_echoing_prompt() {
    for args in [&[][..], &["private prompt", "extra"][..]] {
        let result = invoke(args, None);
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        assert!(result.stderr.is_empty());
    }
}

#[test]
fn invalid_modes_fail_without_output() {
    for mode in ["", "unknown", "private canary"] {
        let result = invoke(&["private prompt"], Some(mode.as_ref()));
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        assert!(result.stderr.is_empty());
    }
}

#[test]
fn missing_daemon_does_not_produce_an_answer() {
    for mode in [None, Some("confirm".as_ref())] {
        let result = invoke(&["private prompt"], mode);
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        assert!(result.stderr.is_empty());
    }
}

#[test]
fn notification_has_no_answer_even_without_daemon() {
    let result = invoke(&["Touch key"], Some("none".as_ref()));
    assert_eq!(result.status.code(), Some(0));
    assert!(result.stdout.is_empty());
    assert!(result.stderr.is_empty());
}

#[cfg(unix)]
#[test]
fn invalid_utf8_mode_is_rejected() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let result = invoke(&["private prompt"], Some(OsStr::from_bytes(b"\xff")));
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    assert!(result.stderr.is_empty());
}

#[cfg(unix)]
#[test]
fn invalid_utf8_argument_is_rejected() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let runtime = tempfile::tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_keyveil-ssh-askpass"))
        .env_clear()
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env("XDG_CONFIG_HOME", runtime.path())
        .arg(OsStr::from_bytes(b"\xff"))
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    assert!(result.stderr.is_empty());
}

#[test]
fn openssh_completion_discards_queued_touch_without_an_answer() {
    use keyveil_daemon::{Command as Request, Event, Kind, read_frame};
    use std::{
        io::{BufReader, Write},
        os::unix::net::UnixListener,
        process::Stdio,
        time::{Duration, Instant},
    };
    let runtime = tempfile::tempdir().unwrap();
    std::fs::create_dir(runtime.path().join("keyveil")).unwrap();
    let listener = UnixListener::bind(runtime.path().join("keyveil/daemon.sock")).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_keyveil-ssh-askpass"))
        .env_clear()
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env("XDG_CONFIG_HOME", runtime.path())
        .env("SSH_ASKPASS_PROMPT", "none")
        .arg("Confirm user presence for key ED25519-SK SHA256:private-canary")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("notifier did not request a lease: {error}");
            }
        }
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut input = BufReader::new(stream.try_clone().unwrap());
    let request: Request = serde_json::from_slice(&read_frame(&mut input).unwrap()).unwrap();
    assert!(matches!(
        request,
        Request::Request {
            kind: Kind::Touch,
            ..
        }
    ));
    writeln!(stream, "{}", serde_json::to_string(&Event::Queued).unwrap()).unwrap();
    assert_eq!(
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) },
        0
    );
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
    assert!(read_frame(&mut input).is_err());
}
