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
