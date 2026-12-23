use std::{
    fs,
    io::Read,
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        net::UnixDatagram,
    },
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Query(Child);
impl Drop for Query {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn start(root: &Path) -> Query {
    fs::create_dir_all(root.join("systemd/ask-password")).unwrap();
    Query(
        Command::new("systemd-ask-password")
            .args(["--user", "--no-tty", "--timeout=2", "fixture"])
            .env("XDG_RUNTIME_DIR", root)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}
fn request(root: &Path) -> (std::path::PathBuf, String) {
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        if let Ok(entries) = fs::read_dir(root.join("systemd/ask-password")) {
            for entry in entries.flatten() {
                if entry.file_name().to_string_lossy().starts_with("ask.")
                    && let Ok(text) = fs::read_to_string(entry.path())
                    && text.contains("Socket=")
                {
                    return (entry.path(), text);
                }
            }
        }
        assert!(Instant::now() < deadline, "request not published");
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn socket(text: &str) -> &str {
    text.lines()
        .find_map(|l| l.strip_prefix("Socket="))
        .unwrap()
}
#[test]
fn actual_querier_accepts_first_reply_and_removes_request() {
    let root = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let mut query = start(root.path());
    let (file, text) = request(root.path());
    assert!(text.contains("Message=fixture"));
    let directory = fs::metadata(root.path()).unwrap();
    assert_eq!(directory.mode() & 0o777, 0o700);
    assert_eq!(fs::metadata(socket(&text)).unwrap().uid(), directory.uid());
    let agent = UnixDatagram::unbound().unwrap();
    agent.send_to(b"+fixture-value\0", socket(&text)).unwrap();
    // A competing agent can race with removal. The requester must return one answer.
    let _ = agent.send_to(b"+other-value\0", socket(&text));
    assert!(query.0.wait().unwrap().success());
    let mut out = String::new();
    query
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    assert_eq!(out, "fixture-value\n");
    assert!(!file.exists());
    assert!(!Path::new(socket(&text)).exists());
}
#[test]
fn actual_querier_cancels_and_expires_without_an_answer() {
    for cancel in [true, false] {
        let root = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let mut query = start(root.path());
        let (file, text) = request(root.path());
        if cancel {
            UnixDatagram::unbound()
                .unwrap()
                .send_to(b"-", socket(&text))
                .unwrap();
        }
        assert!(!query.0.wait().unwrap().success());
        assert!(!file.exists());
        let mut out = String::new();
        query
            .0
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        assert!(out.is_empty());
        assert!(
            UnixDatagram::unbound()
                .unwrap()
                .send_to(b"+late", socket(&text))
                .is_err()
        );
    }
}

#[test]
#[ignore = "requires KEYVEIL_SYSTEMD_AGENT and systemd-ask-password --user"]
fn keyveil_withdraws_queued_dialog_and_handles_next_request() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    let root = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let runtime = root.path();
    fs::create_dir(runtime.join("keyveil")).unwrap();
    let listener = UnixListener::bind(runtime.join("keyveil/daemon.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut first = start(runtime);
    let (file, _) = request(runtime);
    let mut agent = Query(
        Command::new(std::env::var_os("KEYVEIL_SYSTEMD_AGENT").unwrap())
            .arg("--user")
            .env_clear()
            .env("HOME", runtime)
            .env("XDG_RUNTIME_DIR", runtime)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let accept = || {
        let deadline = Instant::now() + Duration::from_secs(2);
        let stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(e) => panic!("missing display request: {e}"),
            }
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut peer = BufReader::new(stream);
        let mut line = String::new();
        peer.read_line(&mut line).unwrap();
        assert!(line.contains(r#""kind":"Interaction""#));
        assert!(!line.contains("fixture"));
        peer
    };
    let mut peer = accept();
    fs::remove_file(file).unwrap();
    peer.get_mut().write_all(b"\"Queued\"\n").unwrap();
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    first.0.kill().unwrap();
    first.0.wait().unwrap();

    let mut next = start(runtime);
    let mut peer = accept();
    peer.get_mut().write_all(b"\"Rejected\"\n").unwrap();
    let start = Instant::now();
    assert!(!next.0.wait().unwrap().success());
    assert!(start.elapsed() < Duration::from_secs(1));
    let mut out = Vec::new();
    next.0.stdout.take().unwrap().read_to_end(&mut out).unwrap();
    assert!(out.is_empty());
    assert!(agent.0.try_wait().unwrap().is_none());
}
