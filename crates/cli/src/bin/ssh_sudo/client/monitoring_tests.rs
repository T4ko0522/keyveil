use super::*;
use std::{
    io::{BufRead, BufReader},
    os::unix::net::UnixListener,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

struct DelayedUi {
    delay: Duration,
    pending: Arc<AtomicBool>,
    closed: bool,
    disconnected: bool,
}

impl DelayedUi {
    fn new(delay: Duration) -> Self {
        Self {
            delay,
            pending: Arc::default(),
            closed: false,
            disconnected: false,
        }
    }
}

impl MonitorUi for DelayedUi {
    fn snapshot(&self, reply: mpsc::Sender<Snapshot>, _: mpsc::Sender<u64>, _: Option<u64>) {
        assert!(
            !self.pending.swap(true, Ordering::SeqCst),
            "duplicate pending UI request"
        );
        let pending = self.pending.clone();
        let delay = self.delay;
        let closed = self.closed;
        if self.disconnected {
            pending.store(false, Ordering::SeqCst);
            return;
        }
        thread::spawn(move || {
            thread::sleep(delay);
            pending.store(false, Ordering::SeqCst);
            let _ = reply.send((closed, false, 0, None));
        });
    }
    fn focus(&self) {}
    fn running(&self) {}
}

type Fixture = (
    tempfile::TempDir,
    Client,
    thread::JoinHandle<()>,
    Connection,
);

fn fixture(delay: Duration) -> Fixture {
    fixture_after_startup(delay, Duration::ZERO, None, None)
}

fn fixture_after_startup(
    delay: Duration,
    startup: Duration,
    revoked: Option<Duration>,
    disconnected: Option<Duration>,
) -> Fixture {
    // Production establishes the SSH connection before requesting the local lease.
    let mut link = connection(startup);
    let (root, client, service) = daemon_until(revoked, disconnected);
    link.write(&delay.as_millis().to_string()).unwrap();
    (root, client, service, link)
}

fn daemon_until(
    revoked: Option<Duration>,
    disconnected: Option<Duration>,
) -> (tempfile::TempDir, Client, thread::JoinHandle<()>) {
    let root = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(root.path().join("daemon.sock")).unwrap();
    let service = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let started = Instant::now();
        while let Ok(frame) = keyveil_daemon::read_frame(&mut reader) {
            if disconnected.is_some_and(|after| started.elapsed() >= after) {
                break;
            }
            assert!(matches!(
                serde_json::from_slice::<Command>(&frame).unwrap(),
                Command::Poll
            ));
            let reply = if revoked.is_some_and(|after| started.elapsed() >= after) {
                Event::Revoked { id: "lease".into() }
            } else {
                Event::Granted { id: "lease".into() }
            };
            if serde_json::to_writer(&mut stream, &reply).is_err()
                || stream.write_all(b"\n").is_err()
            {
                break;
            }
        }
    });
    let client = Client::connect(&root.path().join("daemon.sock")).unwrap();
    (root, client, service)
}

fn connection(startup: Duration) -> Connection {
    let mut child = Process::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "client::monitoring_tests::remote_fixture",
            "--ignored",
            "--nocapture",
        ])
        .env(
            "KEYVEIL_TEST_SSH_STARTUP_MS",
            startup.as_millis().to_string(),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(child.stdout.as_mut().unwrap());
    let mut line = String::new();
    loop {
        line.clear();
        assert_ne!(output.read_line(&mut line).unwrap(), 0);
        if line == "REMOTE_READY\n" {
            break;
        }
    }
    Connection {
        child,
        id: "fixture".into(),
        cache: false,
        sent: true,
    }
}

#[test]
#[ignore = "subprocess fixture for SSH transport tests"]
fn remote_fixture() {
    let startup = std::env::var("KEYVEIL_TEST_SSH_STARTUP_MS").unwrap();
    thread::sleep(Duration::from_millis(startup.parse().unwrap()));
    println!("REMOTE_READY");
    io::stdout().flush().unwrap();
    let mut line = String::new();
    io::stdin().read_line(&mut line).unwrap();
    let delay = Duration::from_millis(line.trim().parse().unwrap());
    let (stop, cancelled) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        io::stdin().read_line(&mut line).unwrap();
        let _ = stop.send(());
    });
    if cancelled.recv_timeout(delay).is_err() {
        println!("exit fixture 0");
        io::stdout().flush().unwrap();
    }
    std::process::exit(0);
}

#[test]
fn delayed_ui_keeps_the_lease_and_remote_result() {
    for (ui_delay, remote_delay) in [(1400, 2200), (3300, 3700)] {
        let (root, mut client, service, mut link) = fixture(Duration::from_millis(remote_delay));
        let panel = DelayedUi::new(Duration::from_millis(ui_delay));
        let (_shutdown, disconnected) = mpsc::channel();
        let result = monitor(
            &panel,
            &mut client,
            "lease",
            &mut link,
            &request(),
            Instant::now() + Duration::from_secs(8),
            disconnected,
        );
        drop(client);
        service.join().unwrap();
        drop(root);
        assert!(
            matches!(result, Ok(ResultCode::Exited(0))),
            "UI delay {ui_delay} ms returned {result:?}"
        );
    }
}

#[test]
fn ssh_startup_does_not_consume_the_monitor_lease() {
    let (root, mut client, service, mut link) = fixture_after_startup(
        Duration::from_millis(2200),
        Duration::from_millis(1200),
        None,
        None,
    );
    let panel = DelayedUi::new(Duration::from_millis(1400));
    let (_shutdown, disconnected) = mpsc::channel();
    let result = monitor(
        &panel,
        &mut client,
        "lease",
        &mut link,
        &request(),
        Instant::now() + Duration::from_secs(8),
        disconnected,
    );
    drop(client);
    service.join().unwrap();
    drop(root);
    assert!(
        matches!(result, Ok(ResultCode::Exited(0))),
        "SSH startup delay returned {result:?}"
    );
}

fn request() -> Request {
    Request::parse(
        &[
            "--login",
            "fixture",
            "--host",
            "fixture.example",
            "--cwd",
            "/",
            "--impact",
            "test",
            "--",
            "/bin/true",
        ]
        .map(String::from),
    )
    .unwrap()
}

#[test]
fn remote_result_is_received_before_a_stalled_ui_replies() {
    let (root, mut client, service, mut link) = fixture(Duration::from_millis(250));
    let panel = DelayedUi::new(Duration::from_millis(3300));
    let (_shutdown, disconnected) = mpsc::channel();
    let result = monitor(
        &panel,
        &mut client,
        "lease",
        &mut link,
        &request(),
        Instant::now() + Duration::from_secs(8),
        disconnected,
    );
    assert_eq!(result.unwrap(), ResultCode::Exited(0));
    assert!(
        panel.pending.load(Ordering::SeqCst),
        "UI replied before the result was observed"
    );
    drop(client);
    service.join().unwrap();
    drop(root);
}

#[test]
fn pending_ui_cannot_approve_and_does_not_extend_the_deadline() {
    let (root, mut client, service, mut link) = fixture(Duration::from_secs(8));
    link.sent = false;
    let panel = DelayedUi::new(Duration::from_secs(3));
    let (_shutdown, disconnected) = mpsc::channel();
    let result = monitor(
        &panel,
        &mut client,
        "lease",
        &mut link,
        &request(),
        Instant::now() + Duration::from_millis(200),
        disconnected,
    );
    assert_eq!(result.unwrap(), ResultCode::Denied);
    assert!(!link.sent);
    assert!(panel.pending.load(Ordering::SeqCst));
    drop(client);
    service.join().unwrap();
    drop(root);
}

#[test]
fn revocation_interrupts_the_remote_wait_without_a_ui_reply() {
    let (root, mut client, service, mut link) = fixture_after_startup(
        Duration::from_secs(8),
        Duration::ZERO,
        Some(Duration::from_millis(150)),
        None,
    );
    let panel = DelayedUi::new(Duration::from_secs(3));
    let (_shutdown, disconnected) = mpsc::channel();
    let result = monitor(
        &panel,
        &mut client,
        "lease",
        &mut link,
        &request(),
        Instant::now() + Duration::from_secs(8),
        disconnected,
    );
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    assert!(panel.pending.load(Ordering::SeqCst));
    drop(client);
    service.join().unwrap();
    drop(root);
}

#[test]
fn daemon_disconnect_interrupts_a_pending_ui_reply() {
    let (root, mut client, service, mut link) = fixture_after_startup(
        Duration::from_secs(8),
        Duration::ZERO,
        None,
        Some(Duration::from_millis(150)),
    );
    let panel = DelayedUi::new(Duration::from_secs(3));
    let (_shutdown, disconnected) = mpsc::channel();
    let result = monitor(
        &panel,
        &mut client,
        "lease",
        &mut link,
        &request(),
        Instant::now() + Duration::from_secs(8),
        disconnected,
    );
    assert!(result.is_err());
    assert!(panel.pending.load(Ordering::SeqCst));
    drop(client);
    service.join().unwrap();
    drop(root);
}

#[test]
fn renderer_shutdown_interrupts_a_pending_ui_reply() {
    let (root, mut client, service, mut link) = fixture(Duration::from_secs(8));
    let panel = DelayedUi::new(Duration::from_secs(3));
    let (shutdown, disconnected) = mpsc::channel();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));
        drop(shutdown);
    });
    let result = monitor(
        &panel,
        &mut client,
        "lease",
        &mut link,
        &request(),
        Instant::now() + Duration::from_secs(8),
        disconnected,
    );
    assert_eq!(result.unwrap(), ResultCode::Unknown);
    assert!(panel.pending.load(Ordering::SeqCst));
    drop(client);
    service.join().unwrap();
    drop(root);
}

#[test]
fn closing_or_disconnecting_the_ui_stops_the_remote_wait() {
    for disconnected_ui in [false, true] {
        let (root, mut client, service, mut link) = fixture(Duration::from_secs(8));
        let mut panel = DelayedUi::new(Duration::from_millis(150));
        panel.closed = true;
        panel.disconnected = disconnected_ui;
        let (_shutdown, disconnected) = mpsc::channel();
        let result = monitor(
            &panel,
            &mut client,
            "lease",
            &mut link,
            &request(),
            Instant::now() + Duration::from_secs(8),
            disconnected,
        );
        assert_eq!(result.unwrap(), ResultCode::Unknown);
        drop(client);
        service.join().unwrap();
        drop(root);
    }
}
