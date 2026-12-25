//! Exercise the restart command against private login and service managers.
use keyveil_daemon::{Client, Command as Request, Event, Kind, State, StatusClient};
use std::{
    fs,
    os::unix::{fs::DirBuilderExt, net::UnixListener},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use zbus::{blocking::connection::Builder, zvariant::OwnedObjectPath};

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ServiceManager(mpsc::Sender<(String, String)>);
#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl ServiceManager {
    fn subscribe(&self) {}

    fn try_restart_unit(&self, name: &str, mode: &str) -> OwnedObjectPath {
        self.0.send((name.to_owned(), mode.to_owned())).unwrap();
        "/org/freedesktop/systemd1/job/1".try_into().unwrap()
    }
}

fn status(socket: &Path) -> Option<keyveil_daemon::Status> {
    StatusClient::connect(socket, false)
        .and_then(|mut client| client.read())
        .ok()
}

fn wait_until(mut ready: impl FnMut() -> bool) {
    let started = Instant::now();
    while !ready() {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "probe timed out"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "requires a built keyveild, dbus-daemon and systemctl"]
fn restart_command_waits_for_display_release_before_requesting_a_service_restart() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let daemon = repo.join("target/debug/keyveild").canonicalize().unwrap();
    let root = Scratch(std::env::temp_dir().join(format!(
        "keyveil-upgrade-{}",
        keyveil_daemon::new_request_id().unwrap()
    )));
    fs::DirBuilder::new().mode(0o700).create(&root.0).unwrap();
    fs::DirBuilder::new()
        .mode(0o700)
        .create(root.0.join("keyveil"))
        .unwrap();
    fs::write(
        root.0.join("keyveil/config.toml"),
        "[logging]\nlevel='off'\n",
    )
    .unwrap();
    let session = keyveil_daemon_poc::fixture::Session::start(&root.0).unwrap();
    let address = format!("unix:path={}", root.0.join("bus.sock").display());
    // systemctl connects directly to this private manager socket. Neither its
    // runtime directory nor either bus address points to the user's manager.
    fs::create_dir(root.0.join("systemd")).unwrap();
    let listener = UnixListener::bind(root.0.join("systemd/private")).unwrap();
    listener.set_nonblocking(true).unwrap();
    let (tx, restarted) = mpsc::channel();
    let (connected, connection) = mpsc::channel();
    let server = thread::spawn(move || {
        let mut accepted = None;
        wait_until(|| match listener.accept() {
            Ok((stream, _)) => {
                accepted = Some(stream);
                true
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => false,
            Err(error) => panic!("private service manager: {error}"),
        });
        let manager = Builder::unix_stream(accepted.unwrap())
            .server(zbus::Guid::generate())
            .unwrap()
            .p2p()
            .serve_at("/org/freedesktop/systemd1", ServiceManager(tx))
            .unwrap()
            .build()
            .unwrap();
        connected.send(manager).unwrap();
    });
    let spawn = |args: &[String]| {
        let mut command = Command::new(&daemon);
        command.env_clear();
        session.configure(&mut command, &root.0);
        command
            .args(args)
            .env("HOME", &root.0)
            .env("XDG_CONFIG_HOME", &root.0)
            .env("XDG_RUNTIME_DIR", &root.0)
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        Process(command.spawn().unwrap())
    };
    let mut daemon = spawn(&[]);
    let socket = root.0.join("keyveil/daemon.sock");
    wait_until(|| {
        assert!(daemon.0.try_wait().unwrap().is_none());
        status(&socket).is_some_and(|s| s.state == State::Idle)
    });
    let mut display = Client::connect(&socket).unwrap();
    assert_eq!(
        display
            .send(&Request::Request {
                id: "switch".into(),
                kind: Kind::AgentSudo,
                deadline_ms: u64::MAX,
            })
            .unwrap(),
        Event::Granted {
            id: "switch".into()
        }
    );
    let mut update = spawn(&["--restart-when-idle".into(), daemon.0.id().to_string()]);
    assert_eq!(
        restarted.recv_timeout(Duration::from_millis(200)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    assert!(update.0.try_wait().unwrap().is_none());
    assert_eq!(
        display.send(&Request::Poll).unwrap(),
        Event::Granted {
            id: "switch".into()
        }
    );
    assert_eq!(
        display
            .send(&Request::Release {
                id: "switch".into()
            })
            .unwrap(),
        Event::Idle
    );
    let manager = connection.recv_timeout(Duration::from_secs(5)).unwrap();
    server.join().unwrap();
    assert_eq!(
        restarted.recv_timeout(Duration::from_secs(5)).unwrap(),
        ("keyveild.service".into(), "replace".into())
    );
    let mut later = Client::connect(&socket).unwrap();
    let request = Request::Request {
        id: "later".into(),
        kind: Kind::Notification,
        deadline_ms: u64::MAX,
    };
    assert_eq!(later.send(&request).unwrap(), Event::Rejected);
    // systemctl waits for its job to finish, as it does with the real manager.
    thread::sleep(Duration::from_millis(50));
    manager
        .emit_signal(
            None::<&str>,
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
            "JobRemoved",
            &(
                1u32,
                OwnedObjectPath::try_from("/org/freedesktop/systemd1/job/1").unwrap(),
                "keyveild.service",
                "done",
            ),
        )
        .unwrap();
    wait_until(|| update.0.try_wait().unwrap().is_some());
    assert!(update.0.wait().unwrap().success());
    assert_eq!(
        later.send(&request).unwrap(),
        Event::Granted { id: "later".into() }
    );
}
