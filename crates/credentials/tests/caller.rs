use keyveil_daemon::{Command as Request, Event, read_frame};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    os::unix::net::UnixListener,
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

fn daemon(runtime: &tempfile::TempDir) -> UnixListener {
    std::fs::create_dir(runtime.path().join("keyveil")).unwrap();
    let socket = UnixListener::bind(runtime.path().join("keyveil/daemon.sock")).unwrap();
    socket.set_nonblocking(true).unwrap();
    socket
}

fn finish_with_denied_requests(mut child: Child, socket: UnixListener) -> (bool, Output) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut requested = false;
    loop {
        match socket.accept() {
            Ok((peer, _)) => {
                requested = true;
                peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut peer = BufReader::new(peer);
                let frame = read_frame(&mut peer).unwrap();
                let Request::Request { id, .. } = serde_json::from_slice(&frame).unwrap() else {
                    panic!("expected display request");
                };
                writeln!(
                    peer.get_mut(),
                    "{}",
                    serde_json::to_string(&Event::Revoked { id }).unwrap()
                )
                .unwrap();
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => (),
            Err(e) => panic!("{e}"),
        }
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() > deadline {
            child.kill().unwrap();
            let output = child.wait_with_output().unwrap();
            panic!(
                "credential request did not finish: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        thread::sleep(Duration::from_millis(5));
    }
    (requested, child.wait_with_output().unwrap())
}

#[test]
fn unrelated_parent_cannot_request_secret_input() {
    for program in [
        env!("CARGO_BIN_EXE_keyveil-git-askpass"),
        env!("CARGO_BIN_EXE_keyveil-sudo-askpass"),
        env!("CARGO_BIN_EXE_keyveil-ssh-askpass"),
        env!("CARGO_BIN_EXE_keyveil-pinentry"),
    ] {
        // A root caller already has authority to request sudo credentials.
        if program.ends_with("sudo-askpass") && rustix::process::geteuid().is_root() {
            continue;
        }
        let runtime = tempfile::tempdir().unwrap();
        let socket = daemon(&runtime);
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("XDG_RUNTIME_DIR", runtime.path())
            .env("XDG_CONFIG_HOME", runtime.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if program.ends_with("askpass") {
            command.arg("test input");
        }
        let mut child = command.spawn().unwrap();
        if program.ends_with("pinentry") {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(b"GETPIN\nBYE\n")
                .unwrap();
        } else {
            drop(child.stdin.take());
        }
        let (requested, output) = finish_with_denied_requests(child, socket);
        assert!(
            !requested,
            "unrelated parent requested a display: {program}"
        );
        if program.ends_with("askpass") {
            assert!(!output.status.success());
            assert!(output.stdout.is_empty());
        } else {
            assert!(!output.stdout.windows(2).any(|value| value == b"D "));
        }
    }
}

#[test]
fn installed_gpg_agent_can_request_a_confirmation() {
    let runtime = tempfile::tempdir().unwrap();
    let socket = daemon(&runtime);
    let agent = option_env!("KEYVEIL_GPG_AGENT_PROGRAM").unwrap_or("/usr/bin/gpg-agent");
    let mut child = Command::new(agent)
        .args(["--server", "--homedir"])
        .arg(runtime.path())
        .arg("--pinentry-program")
        .arg(env!("CARGO_BIN_EXE_keyveil-pinentry"))
        .env_clear()
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env("XDG_CONFIG_HOME", runtime.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"GET_CONFIRMATION test-confirmation\nBYE\n")
        .unwrap();
    let (requested, output) = finish_with_denied_requests(child, socket);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        requested,
        "gpg-agent must retain its confirmation flow: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn installed_ssh_keygen_can_request_a_passphrase() {
    let runtime = tempfile::tempdir().unwrap();
    let socket = daemon(&runtime);
    let keygen = option_env!("KEYVEIL_SSH_KEYGEN_PROGRAM").unwrap_or("/usr/bin/ssh-keygen");
    let key = runtime.path().join("test-key");
    let generated = Command::new(keygen)
        .args(["-q", "-t", "ed25519", "-N", "test-only-passphrase", "-f"])
        .arg(&key)
        .output()
        .unwrap();
    assert!(generated.status.success());
    let child = Command::new(keygen)
        .arg("-y")
        .arg("-f")
        .arg(&key)
        .env_clear()
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env("XDG_CONFIG_HOME", runtime.path())
        .env("DISPLAY", ":keyveil-test")
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("SSH_ASKPASS", env!("CARGO_BIN_EXE_keyveil-ssh-askpass"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (requested, output) = finish_with_denied_requests(child, socket);
    assert!(
        requested,
        "ssh-keygen must retain its input flow: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success());
}

#[test]
fn installed_ssh_add_can_request_a_passphrase() {
    struct Agent(Child);
    impl Drop for Agent {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let runtime = tempfile::tempdir().unwrap();
    let socket = daemon(&runtime);
    let keygen = option_env!("KEYVEIL_SSH_KEYGEN_PROGRAM").unwrap_or("/usr/bin/ssh-keygen");
    let key = runtime.path().join("test-key");
    assert!(
        Command::new(keygen)
            .args(["-q", "-t", "ed25519", "-N", "test-only-passphrase", "-f"])
            .arg(&key)
            .output()
            .unwrap()
            .status
            .success()
    );
    let agent_socket = runtime.path().join("agent.sock");
    let mut agent = Agent(
        Command::new(std::path::Path::new(keygen).with_file_name("ssh-agent"))
            .arg("-D")
            .arg("-a")
            .arg(&agent_socket)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(3);
    while !agent_socket.exists() {
        assert!(agent.0.try_wait().unwrap().is_none());
        assert!(Instant::now() < deadline, "private SSH agent did not start");
        thread::sleep(Duration::from_millis(5));
    }
    let add = option_env!("KEYVEIL_SSH_ADD_PROGRAM").unwrap_or("/usr/bin/ssh-add");
    let child = Command::new(add)
        .arg(&key)
        .env_clear()
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env("XDG_CONFIG_HOME", runtime.path())
        .env("DISPLAY", ":keyveil-test")
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("SSH_ASKPASS", env!("CARGO_BIN_EXE_keyveil-ssh-askpass"))
        .env("SSH_AUTH_SOCK", agent_socket)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (requested, output) = finish_with_denied_requests(child, socket);
    assert!(
        requested,
        "ssh-add must retain its input flow: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success());
}

#[test]
fn installed_git_http_transport_can_request_credentials() {
    let mut programs = vec![keyveil_core::host::Program::Git.path()];
    if let Some(full) = option_env!("KEYVEIL_FULL_GIT_PROGRAM") {
        programs.push(std::path::Path::new(full));
    }
    for program in programs {
        let runtime = tempfile::tempdir().unwrap();
        let socket = daemon(&runtime);
        let http = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = http.local_addr().unwrap();
        http.set_nonblocking(true).unwrap();
        let server = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut peer = loop {
                match http.accept() {
                    Ok((peer, _)) => break BufReader::new(peer),
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(5))
                    }
                    Err(e) => panic!("HTTP client did not connect: {e}"),
                }
            };
            peer.get_ref()
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut line = String::new();
            while peer.read_line(&mut line).unwrap() != 0 {
                if line == "\r\n" {
                    break;
                }
                line.clear();
            }
            peer.get_mut().write_all(b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"keyveil-test\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let child = Command::new(program)
            .arg("ls-remote")
            .arg(format!("http://{address}/test"))
            .env_clear()
            .env("HOME", runtime.path())
            .env("XDG_RUNTIME_DIR", runtime.path())
            .env("XDG_CONFIG_HOME", runtime.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", env!("CARGO_BIN_EXE_keyveil-git-askpass"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (requested, output) = finish_with_denied_requests(child, socket);
        server.join().unwrap();
        assert!(
            requested,
            "Git HTTP transport must retain its credential flow: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
}
