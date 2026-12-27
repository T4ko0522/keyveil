//! Contract fixture. This does not authorize an action or invoke a privileged helper.
use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
};
use zbus::{OwnedVariant, Proxy};

type Subject = (String, HashMap<String, OwnedVariant>);
type Identity = (String, HashMap<String, OwnedVariant>);
struct Bus(Child);
impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[derive(Default)]
struct Authority {
    registered: bool,
}
#[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
impl Authority {
    fn register_authentication_agent(
        &mut self,
        _subject: Subject,
        _locale: &str,
        _object_path: &str,
    ) -> zbus::fdo::Result<()> {
        if self.registered {
            return Err(zbus::fdo::Error::Failed("agent already registered".into()));
        }
        self.registered = true;
        Ok(())
    }
    fn unregister_authentication_agent(
        &mut self,
        _subject: Subject,
        _object_path: &str,
    ) -> zbus::fdo::Result<()> {
        if !self.registered {
            return Err(zbus::fdo::Error::Failed("no agent".into()));
        }
        self.registered = false;
        Ok(())
    }
}
#[derive(Default)]
struct Pending {
    cookie: Option<String>,
    cancelled: bool,
}
struct Agent(Arc<Mutex<Pending>>);
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
enum AgentError {
    Cancelled(String),
    Failed(String),
}
#[zbus::interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Agent {
    async fn begin_authentication(
        &self,
        _action_id: &str,
        _message: &str,
        _icon_name: &str,
        _details: HashMap<String, String>,
        cookie: &str,
        _identities: Vec<Identity>,
    ) -> Result<(), AgentError> {
        {
            let mut p = self.0.lock().unwrap();
            p.cookie = Some(cookie.into());
        }
        loop {
            if self.0.lock().unwrap().cancelled {
                return Err(AgentError::Cancelled("fixture cancellation".into()));
            }
            // Await through zbus's async executor without blocking cancellation dispatch.
            zruntime::SharedRuntime::current()
                .unwrap()
                .sleep(std::time::Duration::from_millis(5))
                .await;
        }
    }
    fn cancel_authentication(&self, cookie: &str) -> Result<(), AgentError> {
        let mut p = self.0.lock().unwrap();
        if p.cookie.as_deref() != Some(cookie) {
            return Err(AgentError::Failed("unknown cookie".into()));
        }
        p.cancelled = true;
        Ok(())
    }
}
#[test]
fn private_bus_registration_conflict_and_cookie_cancellation() {
    let root = tempfile::tempdir().unwrap();
    let mut bus = Bus(Command::new("dbus-daemon")
        .args([
            "--config-file=../../crates/daemon/tests/private-session.conf",
            "--nofork",
            "--print-address=1",
        ])
        .arg(format!(
            "--address=unix:path={}",
            root.path().join("bus").display()
        ))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap());
    let mut address = String::new();
    BufReader::new(bus.0.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    let address = address.trim();
    assert!(
        !address.is_empty(),
        "private dbus-daemon returned no address"
    );
    let pending = Arc::new(Mutex::new(Pending::default()));
    let server = zbus::block_on(
        zbus::connection::Builder::address(address)
            .name("org.freedesktop.PolicyKit1")
            .serve_at(
                "/org/freedesktop/PolicyKit1/Authority",
                Authority::default(),
            )
            .build(),
    )
    .unwrap();
    let client = zbus::block_on(
        zbus::connection::Builder::address(address)
            .serve_at("/fixture/Agent", Agent(pending.clone()))
            .build(),
    )
    .unwrap();
    let authority = zbus::block_on(Proxy::new(
        &client,
        "org.freedesktop.PolicyKit1",
        "/org/freedesktop/PolicyKit1/Authority",
        "org.freedesktop.PolicyKit1.Authority",
    ))
    .unwrap();
    let subject = || {
        (
            "unix-session".to_owned(),
            HashMap::from([(
                "session-id".to_owned(),
                OwnedVariant::from(zbus::Str::from("fixture")),
            )]),
        )
    };
    let path = "/fixture/Agent";
    zbus::block_on(
        authority.call::<_, _, ()>("RegisterAuthenticationAgent", &(subject(), "C", &path)),
    )
    .unwrap();
    assert!(
        zbus::block_on(
            authority.call::<_, _, ()>("RegisterAuthenticationAgent", &(subject(), "C", &path))
        )
        .is_err()
    );
    zbus::block_on(
        authority.call::<_, _, ()>("UnregisterAuthenticationAgent", &(subject(), &path)),
    )
    .unwrap();
    zbus::block_on(
        authority.call::<_, _, ()>("RegisterAuthenticationAgent", &(subject(), "C", &path)),
    )
    .unwrap();
    let agent = zbus::block_on(Proxy::new(
        &server,
        client.unique_name().unwrap().as_str(),
        "/fixture/Agent",
        "org.freedesktop.PolicyKit1.AuthenticationAgent",
    ))
    .unwrap();
    std::thread::scope(|scope| {
        let begin = scope.spawn(|| {
            zbus::block_on(agent.call::<_, _, ()>(
                "BeginAuthentication",
                &(
                    "fixture.action",
                    "fixture",
                    "",
                    HashMap::<String, String>::new(),
                    "cookie",
                    Vec::<Identity>::new(),
                ),
            ))
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while pending.lock().unwrap().cookie.is_none() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            zbus::block_on(agent.call::<_, _, ()>("CancelAuthentication", &("wrong",))).is_err()
        );
        zbus::block_on(agent.call::<_, _, ()>("CancelAuthentication", &("cookie",))).unwrap();
        let err = begin.join().unwrap().unwrap_err();
        match err {
            zbus::Error::MethodError(name, _, _) => {
                assert_eq!(name.as_str(), "org.freedesktop.PolicyKit1.Error.Cancelled")
            }
            other => panic!("unexpected {other}"),
        }
    });
}

struct Login;
#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Login {
    fn get_session(&self, id: &str) -> zbus::fdo::Result<zbus::ObjectPath<'static>> {
        if id != "fixture" {
            return Err(zbus::fdo::Error::UnknownObject("session".into()));
        }
        Ok("/fixture/session".try_into().unwrap())
    }
}

struct LocalSession(u32);
#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl LocalSession {
    #[zbus(property)]
    fn user(&self) -> (u32, zbus::ObjectPath<'static>) {
        (self.0, "/fixture/user".try_into().unwrap())
    }
    #[zbus(property)]
    fn active(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn remote(&self) -> bool {
        false
    }
}

struct Registration(std::sync::mpsc::Sender<(String, String)>);
#[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
impl Registration {
    fn register_authentication_agent(
        &self,
        subject: Subject,
        _locale: &str,
        path: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<()> {
        if subject.0 != "unix-session"
            || subject
                .1
                .get("session-id")
                .and_then(|s| <&str>::try_from(s).ok())
                != Some("fixture")
        {
            return Err(zbus::fdo::Error::InvalidArgs("session".into()));
        }
        self.0
            .send((header.sender().unwrap().to_string(), path.into()))
            .unwrap();
        Ok(())
    }
}

#[test]
#[ignore = "requires KEYVEIL_POLKIT_AGENT and libpolkit-agent"]
fn keyveil_registers_and_exits_on_authority_loss() {
    use std::{
        fs,
        io::Write,
        os::unix::{fs::MetadataExt, net::UnixListener},
        time::{Duration, Instant},
    };
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path();
    fs::create_dir(runtime.join("keyveil")).unwrap();
    let display = UnixListener::bind(runtime.join("keyveil/daemon.sock")).unwrap();
    display.set_nonblocking(true).unwrap();
    let mut bus = Bus(Command::new("dbus-daemon")
        .args([
            "--config-file=../../crates/daemon/tests/private-session.conf",
            "--nofork",
            "--print-address=1",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap());
    let mut address = String::new();
    BufReader::new(bus.0.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    let address = address.trim();
    assert!(address.starts_with("unix:"));
    let (tx, rx) = std::sync::mpsc::channel();
    let server = zbus::block_on(
        zbus::connection::Builder::address(address)
            .name("org.freedesktop.login1")
            .name("org.freedesktop.PolicyKit1")
            .serve_at("/org/freedesktop/login1", Login)
            .serve_at(
                "/fixture/session",
                LocalSession(fs::metadata(runtime).unwrap().uid()),
            )
            .serve_at("/org/freedesktop/PolicyKit1/Authority", Registration(tx))
            .build(),
    )
    .unwrap();
    let mut child = Bus(
        Command::new(std::env::var_os("KEYVEIL_POLKIT_AGENT").unwrap())
            .env_clear()
            .env("DBUS_SYSTEM_BUS_ADDRESS", address)
            .env(
                "LD_LIBRARY_PATH",
                std::env::var_os("LD_LIBRARY_PATH").unwrap_or_default(),
            )
            .env("HOME", runtime)
            .env("XDG_RUNTIME_DIR", runtime)
            .env("XDG_SESSION_ID", "fixture")
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let (sender, path) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let proxy = zbus::block_on(Proxy::new(
        &server,
        sender.as_str(),
        path.as_str(),
        "org.freedesktop.PolicyKit1.AuthenticationAgent",
    ))
    .unwrap();
    std::thread::scope(|scope| {
        let begin = scope.spawn(|| {
            let users: Vec<Identity> = [1001u32, 1002]
                .into_iter()
                .map(|uid| {
                    (
                        "unix-user".into(),
                        HashMap::from([("uid".into(), OwnedVariant::from(uid))]),
                    )
                })
                .collect();
            zbus::block_on(proxy.call::<_, _, ()>(
                "BeginAuthentication",
                &(
                    "fixture.action",
                    "fixture",
                    "",
                    HashMap::<String, String>::new(),
                    "cookie",
                    users,
                ),
            ))
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut stream = loop {
            match display.accept() {
                Ok((stream, _)) => break stream,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(e) => panic!("missing identity dialog: {e}"),
            }
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        assert!(line.contains(r#""kind":"Interaction""#));
        assert!(!line.contains("fixture") && !line.contains("cookie"));
        stream.write_all(b"\"Queued\"\n").unwrap();
        zbus::block_on(server.release_name("org.freedesktop.PolicyKit1")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while child.0.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                let _ = child.0.kill();
                panic!("agent survived authority loss");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(begin.join().unwrap().is_err());
    });
}
