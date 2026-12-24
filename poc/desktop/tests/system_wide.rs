use std::{
    fs,
    io::Read,
    os::unix::net::UnixDatagram,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn private_run() -> bool {
    if std::env::var_os("KEYVEIL_PRIVATE_MOUNT").is_none() {
        assert!(
            Command::new("unshare")
                .args(["--user", "--map-root-user", "--mount", "--fork"])
                .arg(std::env::current_exe().unwrap())
                .args([
                    "--ignored",
                    "--exact",
                    std::thread::current().name().unwrap(),
                    "--nocapture"
                ])
                .env(
                    "KEYVEIL_PRIVATE_MOUNT",
                    fs::read_link("/proc/self/ns/mnt").unwrap()
                )
                .status()
                .unwrap()
                .success()
        );
        return false;
    }
    assert_ne!(
        fs::read_link("/proc/self/ns/mnt").unwrap().as_os_str(),
        std::env::var_os("KEYVEIL_PRIVATE_MOUNT").unwrap()
    );
    assert!(
        Command::new("mount")
            .args(["--make-rprivate", "/"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("mount")
            .args(["-t", "tmpfs", "-o", "mode=755", "tmpfs", "/run"])
            .status()
            .unwrap()
            .success()
    );
    fs::create_dir("/run/systemd").unwrap();
    true
}

#[test]
#[ignore = "requires unprivileged user and mount namespaces"]
fn isolated_system_wide_request_accepts_reply_and_cleans_up() {
    if !private_run() {
        return;
    }
    fs::create_dir("/run/systemd/ask-password").unwrap();
    for mode in ["answer", "cancel", "expire"] {
        let mut child = Command::new("systemd-ask-password")
            .args(["--no-tty", "--timeout=2", "fixture"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        let (file, text) = loop {
            if let Some(value) = fs::read_dir("/run/systemd/ask-password")
                .unwrap()
                .flatten()
                .find_map(|e| {
                    if !e.file_name().to_string_lossy().starts_with("ask.") {
                        return None;
                    }
                    let text = fs::read_to_string(e.path()).ok()?;
                    text.contains("Socket=").then_some((e.path(), text))
                })
            {
                break value;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        };
        let socket = text
            .lines()
            .find_map(|s| s.strip_prefix("Socket="))
            .unwrap();
        let agent = UnixDatagram::unbound().unwrap();
        if mode != "expire" {
            agent
                .send_to(
                    if mode == "cancel" {
                        b"-"
                    } else {
                        b"+fixture-value\0"
                    },
                    socket,
                )
                .unwrap();
        }
        assert_eq!(child.wait().unwrap().success(), mode == "answer");
        let mut output = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut output)
            .unwrap();
        assert_eq!(
            output,
            if mode == "answer" {
                "fixture-value\n"
            } else {
                ""
            }
        );
        assert!(!file.exists());
        assert!(!std::path::Path::new(socket).exists());
        assert!(agent.send_to(b"+late\0", socket).is_err());
    }
}

#[test]
#[ignore = "requires KEYVEIL_SYSTEMD_AGENT and unprivileged user and mount namespaces"]
fn system_dialog_without_a_display_lease_leaves_the_query_to_other_agents() {
    use std::{
        io::{BufRead, BufReader, Write},
        os::{
            fd::OwnedFd,
            unix::net::{UnixListener, UnixStream},
        },
        process::Child,
    };
    struct Running(Child);
    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    fn accept(listener: &UnixListener) -> UnixStream {
        let deadline = Instant::now() + Duration::from_secs(5);
        listener.set_nonblocking(true).unwrap();
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    stream
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    return stream;
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(e) => panic!("missing connection: {e}"),
            }
        }
    }
    let binary = std::env::var_os("KEYVEIL_SYSTEMD_AGENT").unwrap();
    if !private_run() {
        return;
    }
    let runtime = tempfile::tempdir().unwrap();
    fs::create_dir(runtime.path().join("keyveil")).unwrap();
    let display = UnixListener::bind(runtime.path().join("keyveil/daemon.sock")).unwrap();
    let socket = UnixListener::bind("/run/keyveil-systemd-agent.sock").unwrap();
    let _agent = Running(
        Command::new(&binary)
            .arg("--system")
            .env_clear()
            .env("HOME", runtime.path())
            .env("XDG_RUNTIME_DIR", runtime.path())
            .spawn()
            .unwrap(),
    );
    let mut query = Running(
        Command::new("systemd-ask-password")
            .args(["--system", "--no-tty", "--timeout=12", "fixture"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut relay = Running(
        Command::new(&binary)
            .arg("--reply")
            .stdin(OwnedFd::from(accept(&socket)))
            .spawn()
            .unwrap(),
    );
    let mut peer = BufReader::new(accept(&display));
    let mut line = String::new();
    peer.read_line(&mut line).unwrap();
    assert!(line.contains(r#""kind":"Interaction""#) && !line.contains("fixture"));
    peer.get_mut().write_all(b"\"Rejected\"\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while relay.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(relay.0.wait().unwrap().success());
    assert!(query.0.try_wait().unwrap().is_none());
    let request = fs::read_dir("/run/systemd/ask-password")
        .unwrap()
        .flatten()
        .find(|e| e.file_name().as_encoded_bytes().starts_with(b"ask."))
        .unwrap();
    let text = fs::read_to_string(request.path()).unwrap();
    let target = text
        .lines()
        .find_map(|s| s.strip_prefix("Socket="))
        .unwrap();
    UnixDatagram::unbound()
        .unwrap()
        .send_to(b"+other", target)
        .unwrap();
    assert!(query.0.wait().unwrap().success());
    let mut output = String::new();
    query
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut output)
        .unwrap();
    assert_eq!(output, "other\n");
}
