use super::request;
use std::{
    fs,
    os::unix::{fs::PermissionsExt, net::UnixDatagram},
};

#[test]
fn isolated_relay_withdrawal_and_partial_disconnect_do_not_contaminate_next_reply() {
    use std::{
        io::{Read, Write},
        net::Shutdown,
        os::unix::net::UnixStream,
        process::{Command, Stdio},
        thread,
        time::{Duration, Instant},
    };
    const CHILD: &str = "KEYVEIL_PHASE8_SYSTEMD_CHILD";
    const SECRET: &str = "phase8-private-systemd-password";
    if std::env::var_os(CHILD).is_some() {
        keyveil_credentials::memory::protect().unwrap();
        let root = tempfile::tempdir().unwrap();
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let file = root.path().join("ask.fixture");
        let socket = root.path().join("socket");
        let receiver = UnixDatagram::bind(&socket).unwrap();
        receiver
            .set_read_timeout(Some(Duration::from_millis(30)))
            .unwrap();
        let owner = rustix::process::geteuid().as_raw();
        for action in ["answer", "cancel", "withdraw", "partial", "answer"] {
            fs::write(
                &file,
                format!(
                    "[Ask]\nPID={}\nSocket={}\nMessage=current-question\n",
                    std::process::id(),
                    socket.display()
                ),
            )
            .unwrap();
            let (mut client, server) = UnixStream::pair().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            thread::scope(|scope| {
                let worker = scope.spawn(|| super::relay::serve(server, root.path()));
                if action == "partial" {
                    let expected = request::Request::load(&file).unwrap().snapshot();
                    client.write_all(b"ask.fixture\n").unwrap();
                    let mut snapshot = vec![0; expected.len()];
                    client.read_exact(&mut snapshot).unwrap();
                    assert_eq!(snapshot, expected.as_bytes());
                    client
                        .write_all(&((SECRET.len() + 2) as u16).to_be_bytes())
                        .unwrap();
                    client.write_all(b"+").unwrap();
                    client.write_all(SECRET.as_bytes()).unwrap();
                    client.shutdown(Shutdown::Both).unwrap();
                } else {
                    let query = request::Request::via_relay(&file, client, owner).unwrap();
                    match action {
                        "answer" => query.reply(Some(SECRET)).unwrap(),
                        "cancel" => query.reply(None).unwrap(),
                        "withdraw" => (),
                        _ => unreachable!(),
                    }
                    drop(query);
                }
                assert_eq!(worker.join().unwrap().is_ok(), action != "partial");
            });
            let mut data = [0; 128];
            match action {
                "answer" => {
                    let size = receiver.recv(&mut data).unwrap();
                    assert_eq!(&data[..size], format!("+{SECRET}").as_bytes());
                }
                "cancel" => {
                    assert_eq!(receiver.recv(&mut data).unwrap(), 1);
                    assert_eq!(data[0], b'-');
                }
                "withdraw" | "partial" => assert!(receiver.recv(&mut data).is_err()),
                _ => unreachable!(),
            }
            assert!(
                receiver.recv(&mut data).is_err(),
                "duplicate or stale reply"
            );
        }
        return;
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::isolated_relay_withdrawal_and_partial_disconnect_do_not_contaminate_next_reply",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > Duration::from_secs(15) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("isolated systemd relay fixture timed out");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    for log in [&output.stdout, &output.stderr] {
        assert!(
            !log.windows(SECRET.len())
                .any(|bytes| bytes == SECRET.as_bytes())
        );
    }
    assert!(
        output.status.success(),
        "isolated systemd relay fixture failed"
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed; 0 failed"));
}

#[test]
fn request_rejects_expiration_and_replacement_before_reply() {
    let root = tempfile::tempdir().unwrap();
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let socket = root.path().join("socket");
    let receiver = UnixDatagram::bind(&socket).unwrap();
    receiver.set_nonblocking(true).unwrap();
    let file = root.path().join("ask.fixture");
    let text = format!(
        "[Ask]\nPID={}\nSocket={}\nNotAfter=0\nMessage=fixture\n",
        std::process::id(),
        socket.display()
    );
    fs::write(&file, &text).unwrap();
    let query = request::Request::load(&file).unwrap();
    fs::write(&file, text.replace("fixture", "changed")).unwrap();
    assert!(query.reply(Some("value")).is_err());
    assert!(receiver.recv(&mut [0; 32]).is_err());
    fs::write(&file, text.replace("NotAfter=0", "NotAfter=1")).unwrap();
    assert!(request::Request::load(&file).is_err());
}

#[test]
fn request_sends_answer_and_cancellation_only_to_its_socket() {
    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("socket");
    let receiver = UnixDatagram::bind(&socket).unwrap();
    let file = root.path().join("ask.fixture");
    fs::write(
        &file,
        format!(
            "[Ask]\nPID={}\nSocket={}\nMessage=fixture\n",
            std::process::id(),
            socket.display()
        ),
    )
    .unwrap();
    let query = request::Request::load(&file).unwrap();
    query.reply(Some("fixture-value")).unwrap();
    let mut data = [0; 64];
    let size = receiver.recv(&mut data).unwrap();
    assert_eq!(&data[..size], b"+fixture-value");
    query.reply(None).unwrap();
    assert_eq!(receiver.recv(&mut data).unwrap(), 1);
    assert_eq!(data[0], b'-');
    assert!(query.reply(Some("bad\0value")).is_err());
}

#[test]
fn rejects_symlinks_writable_requests_and_foreign_socket_paths() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("socket");
    let _receiver = UnixDatagram::bind(&socket).unwrap();
    let file = root.path().join("ask.fixture");
    let text = format!(
        "[Ask]\nPID={}\nSocket={}\nMessage=fixture\n",
        std::process::id(),
        socket.display()
    );
    fs::write(&file, &text).unwrap();
    let link = root.path().join("ask.link");
    symlink(&file, &link).unwrap();
    assert!(request::Request::load(&link).is_err());
    fs::set_permissions(&file, fs::Permissions::from_mode(0o666)).unwrap();
    assert!(request::Request::load(&file).is_err());
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(
        &file,
        text.replace(socket.to_str().unwrap(), "/tmp/unrelated-socket"),
    )
    .unwrap();
    assert!(request::Request::load(&file).is_err());
}

#[test]
fn real_systemd_user_query_accepts_validated_answer() {
    use std::{
        io::Read,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let root = tempfile::tempdir().unwrap();
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let directory = root.path().join("systemd/ask-password");
    fs::create_dir_all(&directory).unwrap();
    let mut query = Command::new("systemd-ask-password")
        .args(["--user", "--no-tty", "--timeout=3", "fixture"])
        .env("XDG_RUNTIME_DIR", root.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    let request = loop {
        if let Some(request) = fs::read_dir(&directory)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().as_encoded_bytes().starts_with(b"ask."))
            .find_map(|entry| request::Request::load(&entry.path()).ok())
        {
            break request;
        }
        if Instant::now() >= deadline {
            let _ = query.kill();
            let _ = query.wait();
            panic!("request not published");
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    request.reply(Some("fixture-value")).unwrap();
    assert!(query.wait().unwrap().success());
    let mut output = String::new();
    query
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut output)
        .unwrap();
    assert_eq!(output, "fixture-value\n");
    assert!(!request.valid());
}

#[test]
fn replacement_socket_never_receives_the_old_request_answer() {
    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("socket");
    let original = UnixDatagram::bind(&socket).unwrap();
    let file = root.path().join("ask.fixture");
    fs::write(
        &file,
        format!(
            "[Ask]\nPID={}\nSocket={}\nMessage=fixture\n",
            std::process::id(),
            socket.display()
        ),
    )
    .unwrap();
    let request = request::Request::load(&file).unwrap();
    fs::remove_file(&socket).unwrap();
    let replacement = UnixDatagram::bind(&socket).unwrap();
    replacement.set_nonblocking(true).unwrap();
    original.set_nonblocking(true).unwrap();
    assert!(request.reply(Some("fixture-value")).is_err());
    assert!(original.recv(&mut [0; 32]).is_err());
    assert!(replacement.recv(&mut [0; 32]).is_err());
}

#[test]
fn full_reply_queue_returns_an_error_without_blocking() {
    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("socket");
    let _receiver = UnixDatagram::bind(&socket).unwrap();
    let file = root.path().join("ask.fixture");
    fs::write(
        &file,
        format!(
            "[Ask]\nPID={}\nSocket={}\nMessage=fixture\n",
            std::process::id(),
            socket.display()
        ),
    )
    .unwrap();
    let request = request::Request::load(&file).unwrap();
    for _ in 0..1024 {
        if let Err(error) = request.reply(Some("fixture")) {
            assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
            return;
        }
    }
    panic!("reply queue never became full");
}

#[test]
fn silent_input_requests_never_allow_visible_feedback_even_with_echo() {
    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("socket");
    let _receiver = UnixDatagram::bind(&socket).unwrap();
    let file = root.path().join("ask.fixture");
    for value in ["1", "yes", "true", "on", "YES"] {
        fs::write(
            &file,
            format!(
                "[Ask]\nPID={}\nSocket={}\nMessage=fixture\nSilent = {value}\nEcho=1\n",
                std::process::id(),
                socket.display()
            ),
        )
        .unwrap();
        let query = request::Request::load(&file).unwrap();
        assert_eq!(query.feedback, keyveil_overlay::PasswordFeedback::Silent);
    }
}

#[test]
fn system_reply_is_bound_to_the_validated_request() {
    use std::{os::unix::net::UnixStream, thread, time::Duration};

    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("socket");
    let receiver = UnixDatagram::bind(&socket).unwrap();
    receiver
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    let file = root.path().join("ask.fixture");
    let owner = rustix::process::geteuid().as_raw();
    for (answer, expected) in [
        (Some("fixture"), b"+fixture".as_slice()),
        (None, b"-".as_slice()),
    ] {
        fs::write(
            &file,
            format!(
                "[Ask]\nPID={}\nSocket={}\nMessage=fixture\n",
                std::process::id(),
                socket.display()
            ),
        )
        .unwrap();
        let (client, server) = UnixStream::pair().unwrap();
        thread::scope(|scope| {
            let worker = scope.spawn(|| super::relay::serve(server, root.path()));
            let request = request::Request::via_relay(&file, client, owner).unwrap();
            request.reply(answer).unwrap();
            worker.join().unwrap().unwrap();
        });
        let mut data = [0; 64];
        let size = receiver.recv(&mut data).unwrap();
        assert_eq!(&data[..size], expected);
    }
}

#[test]
fn discovery_handles_late_directory_creation_and_atomic_replacement() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("ask-password");
    let mut watcher = super::watch::Watcher::default();
    assert!(watcher.pending(&directory).unwrap().is_empty());
    fs::create_dir(&directory).unwrap();
    watcher.wait().unwrap();

    let first = directory.join("ask.1");
    let second = directory.join("ask.2");
    let temp = directory.join("tmp");
    fs::write(&second, "two").unwrap();
    fs::write(&first, "one").unwrap();
    fs::write(&temp, "replacement").unwrap();
    assert_eq!(
        watcher.pending(&directory).unwrap(),
        [first.clone(), second]
    );
    assert!(watcher.pending(&directory).unwrap().is_empty());
    fs::rename(temp, &first).unwrap();
    watcher.wait().unwrap();
    assert_eq!(watcher.pending(&directory).unwrap(), [first]);
}

#[test]
fn relay_startup_race_retries_the_pending_request_without_a_new_file_event() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("ask.1");
    fs::write(&path, "fixture").unwrap();
    let mut watcher = super::watch::Watcher::default();
    assert_eq!(
        watcher.pending(root.path()).unwrap(),
        std::slice::from_ref(&path)
    );
    watcher.retry(&path);
    watcher.wait().unwrap();
    assert_eq!(watcher.pending(root.path()).unwrap(), [path]);
    assert!(watcher.pending(root.path()).unwrap().is_empty());
}

#[test]
fn optional_prompt_and_extension_fields_preserve_the_requested_feedback() {
    use keyveil_overlay::PasswordFeedback;
    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("socket");
    let _receiver = UnixDatagram::bind(&socket).unwrap();
    let file = root.path().join("ask.fixture");
    let base = format!(
        "[Ask]\nPID={}\nSocket={}\nExtension=a\nExtension=b\nAcceptCached=yes\nId=cryptsetup:fixture\n",
        std::process::id(),
        socket.display()
    );
    for (options, expected) in [
        ("", PasswordFeedback::Masked),
        ("Echo=off", PasswordFeedback::Masked),
        ("Echo=yes\nSilent=0", PasswordFeedback::Echo),
    ] {
        fs::write(&file, format!("{base}{options}\n")).unwrap();
        let request = request::Request::load(&file).unwrap();
        assert_eq!(request.feedback, expected);
        assert_eq!(request.message, "cryptsetup:fixture");
    }
    for options in [
        "Silent=maybe",
        "Echo=yes\nEcho=no",
        "Silent=yes\nSilent =no",
        "Echo=invalid",
    ] {
        fs::write(&file, format!("{base}Message=fixture\n{options}\n")).unwrap();
        assert!(request::Request::load(&file).is_err());
    }
}

#[test]
fn relay_withdrawal_and_invalid_frames_never_send_a_datagram() {
    use std::{
        io::{Read, Write},
        os::unix::net::UnixStream,
        thread,
        time::Duration,
    };
    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("socket");
    let receiver = UnixDatagram::bind(&socket).unwrap();
    receiver.set_nonblocking(true).unwrap();
    let file = root.path().join("ask.fixture");
    fs::write(
        &file,
        format!(
            "[Ask]\nPID={}\nSocket={}\nMessage=fixture\n",
            std::process::id(),
            socket.display()
        ),
    )
    .unwrap();
    for packet in [
        b"".as_slice(),
        b"\0",
        b"\0\0",
        b"\xff\xff",
        b"\0\x02+\xff",
        b"\0\x02--",
        b"\0\x03+\0a",
        b"\0\x04+ab",
        b"\0\x01?",
        b"\0\x02+x",
    ] {
        let (mut client, server) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        thread::scope(|scope| {
            let worker = scope.spawn(|| super::relay::serve(server, root.path()));
            client.write_all(b"ask.fixture\n").unwrap();
            let mut snapshot = vec![0; request::Request::load(&file).unwrap().snapshot().len()];
            client.read_exact(&mut snapshot).unwrap();
            if packet == b"\0\x02+x" {
                fs::remove_file(&file).unwrap();
            }
            client.write_all(packet).unwrap();
            drop(client);
            let outcome = worker.join().unwrap();
            assert_eq!(outcome.is_ok(), packet.is_empty());
            assert_eq!(
                receiver.recv(&mut [0; 32]).unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        });
    }
}

#[test]
fn relay_refuses_paths_and_untrusted_peers() {
    use std::{io::Write, os::unix::net::UnixStream};
    let root = tempfile::tempdir().unwrap();
    for name in [
        "/tmp/ask.fixture",
        "ask.x/../ask.fixture",
        "unrelated",
        "ask.",
    ] {
        let (mut client, server) = UnixStream::pair().unwrap();
        writeln!(client, "{name}").unwrap();
        assert_eq!(
            super::relay::serve(server, root.path()).unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
    }
    let (client, _server) = UnixStream::pair().unwrap();
    let wrong = rustix::process::geteuid().as_raw() ^ 1;
    let result = request::Request::via_relay(&root.path().join("ask.fixture"), client, wrong);
    assert!(matches!(result, Err(e) if e.kind() == std::io::ErrorKind::InvalidData));
}
