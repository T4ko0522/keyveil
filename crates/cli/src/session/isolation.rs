use super::*;
use std::os::unix::fs::MetadataExt;

const CHILD: &str = "KEYVEIL_SCOPE_TEST_SOCKET";
const ID: &str = "00000000-0000-0000-0000-000000000001";

#[test]
fn distinct_terminal_sessions_cannot_share_a_cached_endpoint() {
    if let Some(path) = env::var_os(CHILD) {
        assert!(unsafe { libc::setsid() } > 0);
        unsafe {
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
        }
        let (_master, slave) = terminal::attach().unwrap();
        let mut stream = UnixStream::connect(path).unwrap();
        stream
            .write_all(&slave.metadata().unwrap().rdev().to_ne_bytes())
            .unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        expect(&mut stream, b'X').unwrap();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scope");
    let listener = UnixListener::bind(&path).unwrap();
    listener.set_nonblocking(true).unwrap();
    let start = Instant::now();
    let spawn = || {
        let mut child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "session::isolation::distinct_terminal_sessions_cannot_share_a_cached_endpoint",
            ])
            .env(CHILD, &path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut stream = loop {
            match listener.accept() {
                Ok((s, _)) => break s,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    assert!(
                        child.try_wait().unwrap().is_none()
                            && start.elapsed() < Duration::from_secs(4)
                    );
                    thread::sleep(Duration::from_millis(10));
                }
                Err(e) => panic!("{e}"),
            }
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut bytes = [0; 8];
        stream.read_exact(&mut bytes).unwrap();
        let pid = peer_pid(&stream).unwrap();
        assert_eq!(pid, child.id() as i32);
        assert_eq!(sid(pid).unwrap(), pid);
        (child, stream, u64::from_ne_bytes(bytes), pid)
    };
    let (mut first, mut a, tty_a, pid_a) = spawn();
    let (mut second, mut b, tty_b, pid_b) = spawn();
    assert_ne!(tty_a, tty_b);
    let daemon = std::process::id() as i32;
    let key = scope(true, ID, daemon, pid_a);
    assert!(authorize_scope(&key, ID, daemon, pid_a).unwrap());
    assert!(authorize_scope(&key, ID, daemon, pid_b).is_err());
    assert!(authorize_scope(&key, ID, daemon + 1, pid_a).is_err());
    assert!(!authorize_scope(ID, ID, daemon, pid_a).unwrap());
    for stream in [&mut a, &mut b] {
        stream.write_all(b"X").unwrap();
    }
    assert!(first.wait().unwrap().success());
    assert!(second.wait().unwrap().success());
}

#[test]
fn idle_terminal_expires_at_five_minutes() {
    assert!(accepting(Duration::from_millis(299_999)));
    assert!(!accepting(Duration::from_secs(300)));
}
