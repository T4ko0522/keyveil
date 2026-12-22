//! Contract fixture. This does not authorize an action or invoke a privileged helper.
use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
};
use zbus::{blocking::Proxy, zvariant::OwnedValue};

type Subject = (String, HashMap<String, OwnedValue>);
type Identity = (String, HashMap<String, OwnedValue>);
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
            async_io::Timer::after(std::time::Duration::from_millis(5)).await;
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
    let server = zbus::blocking::connection::Builder::address(address)
        .unwrap()
        .name("org.freedesktop.PolicyKit1")
        .unwrap()
        .serve_at(
            "/org/freedesktop/PolicyKit1/Authority",
            Authority::default(),
        )
        .unwrap()
        .build()
        .unwrap();
    let client = zbus::blocking::connection::Builder::address(address)
        .unwrap()
        .serve_at("/fixture/Agent", Agent(pending.clone()))
        .unwrap()
        .build()
        .unwrap();
    let authority = Proxy::new(
        &client,
        "org.freedesktop.PolicyKit1",
        "/org/freedesktop/PolicyKit1/Authority",
        "org.freedesktop.PolicyKit1.Authority",
    )
    .unwrap();
    let subject = || {
        (
            "unix-session".to_owned(),
            HashMap::from([(
                "session-id".to_owned(),
                OwnedValue::from(zbus::zvariant::Str::from("fixture")),
            )]),
        )
    };
    let path = "/fixture/Agent";
    authority
        .call::<_, _, ()>("RegisterAuthenticationAgent", &(subject(), "C", &path))
        .unwrap();
    assert!(
        authority
            .call::<_, _, ()>("RegisterAuthenticationAgent", &(subject(), "C", &path))
            .is_err()
    );
    authority
        .call::<_, _, ()>("UnregisterAuthenticationAgent", &(subject(), &path))
        .unwrap();
    authority
        .call::<_, _, ()>("RegisterAuthenticationAgent", &(subject(), "C", &path))
        .unwrap();
    let agent = Proxy::new(
        &server,
        client.unique_name().unwrap().as_str(),
        "/fixture/Agent",
        "org.freedesktop.PolicyKit1.AuthenticationAgent",
    )
    .unwrap();
    std::thread::scope(|scope| {
        let begin = scope.spawn(|| {
            agent.call::<_, _, ()>(
                "BeginAuthentication",
                &(
                    "fixture.action",
                    "fixture",
                    "",
                    HashMap::<String, String>::new(),
                    "cookie",
                    Vec::<Identity>::new(),
                ),
            )
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while pending.lock().unwrap().cookie.is_none() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            agent
                .call::<_, _, ()>("CancelAuthentication", &("wrong",))
                .is_err()
        );
        agent
            .call::<_, _, ()>("CancelAuthentication", &("cookie",))
            .unwrap();
        let err = begin.join().unwrap().unwrap_err();
        match err {
            zbus::Error::MethodError(name, _, _) => {
                assert_eq!(name.as_str(), "org.freedesktop.PolicyKit1.Error.Cancelled")
            }
            other => panic!("unexpected {other}"),
        }
    });
}
