use std::{fs, process::Command};
#[test]
fn unavailable_daemon_fails_closed_and_records_without_argv() {
    let tmp = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_keyveil"))
            .env_clear()
            .env("HOME", tmp.path())
            .env("XDG_RUNTIME_DIR", tmp.path())
            .args(args)
            .output()
            .unwrap()
    };
    let result = run(&[
        "sudo",
        "--impact",
        "private-impact",
        "--harness",
        "codex",
        "--",
        "/bin/echo",
        "private-arg",
    ]);
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    let audit = fs::read_to_string(tmp.path().join(".local/state/keyveil/audit.jsonl")).unwrap();
    assert_eq!(audit.lines().count(), 2);
    assert!(!audit.contains("private-"));
    let records = run(&[
        "history",
        "--type",
        "agent-sudo",
        "--harness",
        "codex",
        "--since",
        "24h",
        "--result",
        "failed",
        "--json",
    ]);
    assert!(records.status.success());
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&records.stdout).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["event"]["reason"], "unavailable");
    assert!(!run(&["history", "--since", "-1h"]).status.success());
    assert!(
        !run(&["sudo", "--impact", "no", "--", "relative"])
            .status
            .success()
    );
}

#[test]
fn denied_lease_sends_no_execution_context_and_does_not_draw() {
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixListener,
    };
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("keyveil");
    fs::create_dir(&dir).unwrap();
    let listener = UnixListener::bind(dir.join("daemon.sock")).unwrap();
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut packet = String::new();
        BufReader::new(&stream).read_line(&mut packet).unwrap();
        assert!(!packet.contains("marker"));
        let value: serde_json::Value = serde_json::from_str(&packet).unwrap();
        assert_eq!(value["Request"]["kind"], "AgentSudo");
        stream.write_all(b"\"Rejected\"\n").unwrap();
    });
    let out = Command::new(env!("CARGO_BIN_EXE_keyveil"))
        .env_clear()
        .env("HOME", tmp.path())
        .env("XDG_RUNTIME_DIR", tmp.path())
        .args(["sudo", "--impact", "marker", "--", "/marker", "marker"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    worker.join().unwrap();
    let audit = fs::read_to_string(tmp.path().join(".local/state/keyveil/audit.jsonl")).unwrap();
    assert!(audit.contains("\"reason\":\"rejected\""));
    assert!(out.stdout.is_empty());
}

#[test]
fn queued_sudo_returns_only_its_own_grant_when_binding_fails() {
    use keyveil_daemon::{Command as Wire, Event, Kind, read_frame};
    use std::{
        io::{BufReader, Write},
        os::unix::net::UnixListener,
        time::Duration,
    };
    for ours in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("keyveil");
        fs::create_dir(&dir).unwrap();
        let listener = UnixListener::bind(dir.join("daemon.sock")).unwrap();
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut next = || -> std::io::Result<Wire> {
                Ok(serde_json::from_slice(&read_frame(&mut reader)?)?)
            };
            let mut reply = |event: Event| {
                writeln!(stream, "{}", serde_json::to_string(&event).unwrap()).unwrap()
            };
            let Wire::Request {
                id,
                kind: Kind::AgentSudo,
                ..
            } = next().unwrap()
            else {
                panic!("expected a local sudo lease")
            };
            reply(Event::Queued);
            assert!(matches!(next(), Ok(Wire::Poll)));
            reply(Event::Granted {
                id: if ours { id.clone() } else { "foreign".into() },
            });
            if ours {
                loop {
                    match next().unwrap() {
                        Wire::Poll => reply(Event::Granted { id: id.clone() }),
                        Wire::Release { id: owner } if owner == id => {
                            reply(Event::Idle);
                            break;
                        }
                        command => panic!("unexpected lease command: {command:?}"),
                    }
                }
            }
            assert_eq!(
                next().unwrap_err().kind(),
                std::io::ErrorKind::UnexpectedEof
            );
        });
        let out = Command::new(env!("CARGO_BIN_EXE_keyveil"))
            .env_clear()
            .env("HOME", tmp.path())
            .env("XDG_RUNTIME_DIR", tmp.path())
            .args(["sudo", "--impact", "test", "--"])
            .arg(tmp.path().join("missing-executable"))
            .output()
            .unwrap();
        worker.join().unwrap();
        assert_eq!(out.status.code(), Some(1));
        let audit =
            fs::read_to_string(tmp.path().join(".local/state/keyveil/audit.jsonl")).unwrap();
        let record: serde_json::Value =
            serde_json::from_str(audit.lines().last().unwrap()).unwrap();
        assert_eq!(
            record["event"]["reason"],
            if ours { "unavailable" } else { "lease-lost" }
        );
    }
}

#[test]
fn invalid_theme_rejected_before_ipc() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join(".config/keyveil");
    fs::create_dir_all(&dir).unwrap();
    for config in [
        "[theme]\nradius=nan",
        "[theme]\nscale=nan",
        "[theme]\nscale=0.49",
        "[theme]\nscale=2.01",
        "[overlay.monitors.DP-1]\nscale=0",
        "[theme]\nfont_size=nan",
        "[theme]\nfont_size=7.9",
        "[theme]\nfont_size=20.1",
        "[theme]\nwidth=nan",
        "[theme]\nwidth=379.9",
        "[theme]\nwidth=1200.1",
        "[theme]\nbackground=[1.0,1.0,1.0,2.0]",
        "[touch]\nwaiting_file='relative'",
    ] {
        fs::write(dir.join("config.toml"), config).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_keyveil"))
            .env_clear()
            .env("HOME", tmp.path())
            .arg("history")
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2));
    }
}

#[test]
fn theme_dimension_boundaries_are_accepted() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join(".config/keyveil");
    fs::create_dir_all(&dir).unwrap();
    for config in [
        "[theme]\nscale=0.5\nfont_size=8.0\nwidth=380.0",
        "[theme]\nscale=2.0\nfont_size=20.0\nwidth=1200.0",
    ] {
        fs::write(dir.join("config.toml"), config).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_keyveil"))
            .env_clear()
            .env("HOME", tmp.path())
            .arg("history")
            .output()
            .unwrap();
        assert!(result.status.success(), "{:?}", result.stderr);
    }
}

#[test]
fn config_check_validates_without_daemon_or_history() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join(".config/keyveil");
    fs::create_dir_all(&dir).unwrap();
    let check = || {
        Command::new(env!("CARGO_BIN_EXE_keyveil"))
            .env_clear()
            .env("HOME", tmp.path())
            .args(["config", "check"])
            .output()
            .unwrap()
    };
    assert!(check().status.success());
    fs::write(dir.join("config.toml"), "[touch]\nopenpgp_detector=true").unwrap();
    assert!(check().status.success());
    fs::write(dir.join("config.toml"), "[touch]\nopenpgp_detector='yes'").unwrap();
    assert_eq!(check().status.code(), Some(2));
    fs::write(dir.join("config.toml"), "unknown_key=true").unwrap();
    assert_eq!(check().status.code(), Some(2));
    assert!(!tmp.path().join(".local/state").exists());
}

#[test]
fn openpgp_wait_withdraws_its_touch_request_on_eof() {
    use keyveil_daemon::{Command as Request, Event, Kind, read_frame};
    use std::{
        io::{BufReader, Write},
        os::unix::net::UnixListener,
        process::Stdio,
        time::Duration,
    };
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("keyveil")).unwrap();
    let listener = UnixListener::bind(tmp.path().join("keyveil/daemon.sock")).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_keyveil"))
        .env_clear()
        .env("HOME", tmp.path())
        .env("XDG_RUNTIME_DIR", tmp.path())
        .args(["notify", "--openpgp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    listener.set_nonblocking(true).unwrap();
    let start = std::time::Instant::now();
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    && start.elapsed() < Duration::from_secs(10)
                    && child.try_wait().unwrap().is_none() =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("missing touch request: {error}");
            }
        }
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let request: Request = serde_json::from_slice(&read_frame(&mut reader).unwrap()).unwrap();
    assert!(matches!(
        request,
        Request::Request {
            kind: Kind::Touch,
            ..
        }
    ));
    drop(child.stdin.take());
    loop {
        writeln!(stream, "{}", serde_json::to_string(&Event::Queued).unwrap()).unwrap();
        match read_frame(&mut reader) {
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Ok(frame) if start.elapsed() < Duration::from_secs(10) => {
                assert!(matches!(
                    serde_json::from_slice(&frame).unwrap(),
                    Request::Poll
                ));
            }
            _ => panic!("queued notification was not withdrawn"),
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success() && output.stdout.is_empty());
}

#[test]
fn focus_uses_a_dedicated_request_without_context() {
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixListener,
    };
    for (reply, expected) in [("Focused", 0), ("Rejected", 1)] {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("keyveil")).unwrap();
        let listener = UnixListener::bind(tmp.path().join("keyveil/daemon.sock")).unwrap();
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut packet = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut packet)
                .unwrap();
            assert_eq!(packet, "\"Focus\"\n");
            writeln!(stream, "\"{reply}\"").unwrap();
        });
        let result = Command::new(env!("CARGO_BIN_EXE_keyveil"))
            .env_clear()
            .env("HOME", tmp.path())
            .env("XDG_RUNTIME_DIR", tmp.path())
            .arg("focus")
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(expected));
        worker.join().unwrap();
    }
}

#[test]
fn control_commands_never_contact_a_relative_runtime_socket() {
    use std::os::unix::net::UnixListener;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("keyveil");
    fs::create_dir(&dir).unwrap();
    let listener = UnixListener::bind(dir.join("daemon.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    for command in ["focus", "reload", "status"] {
        let output = Command::new(env!("CARGO_BIN_EXE_keyveil"))
            .env_clear()
            .env("XDG_RUNTIME_DIR", ".")
            .current_dir(tmp.path())
            .arg(command)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}
