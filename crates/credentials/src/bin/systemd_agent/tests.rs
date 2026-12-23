use super::request;
use std::{
    fs,
    os::unix::{fs::PermissionsExt, net::UnixDatagram},
};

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
fn silent_input_requests_are_not_presented_with_visible_feedback() {
    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("socket");
    let _receiver = UnixDatagram::bind(&socket).unwrap();
    let file = root.path().join("ask.fixture");
    for value in ["1", "yes", "true", "on"] {
        fs::write(
            &file,
            format!(
                "[Ask]\nPID={}\nSocket={}\nMessage=fixture\nSilent={value}\n",
                std::process::id(),
                socket.display()
            ),
        )
        .unwrap();
        assert!(request::Request::load(&file).is_err());
    }
}
