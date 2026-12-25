#[path = "polkit_agent/identity.rs"]
mod identity;
#[path = "polkit_agent/native.rs"]
mod native;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use zbus::{message::Header, zvariant::OwnedValue};
const PATH: &str = "/org/keyveil/AuthenticationAgent";
const AUTHORITY: &str = "org.freedesktop.PolicyKit1";
type Pending = (String, Arc<AtomicBool>);
struct Agent {
    authority: String,
    active: Mutex<Option<Pending>>,
}
impl Agent {
    fn pending(&self) -> zbus::fdo::Result<std::sync::MutexGuard<'_, Option<Pending>>> {
        self.active.lock().map_err(|poisoned| {
            // A partial request is only taken to cancel and discard it. The
            // poisoned state remains unavailable for subsequent requests.
            if let Some((_, stop)) = poisoned.into_inner().take() {
                stop.store(true, Ordering::Release);
            }
            zbus::fdo::Error::Failed("Authentication state unavailable".into())
        })
    }
    fn sender(&self, header: &Header<'_>) -> zbus::fdo::Result<()> {
        if header.sender().map(|s| s.as_str()) != Some(self.authority.as_str()) {
            return Err(zbus::fdo::Error::AccessDenied(
                "Only the registered authority may authenticate".into(),
            ));
        }
        Ok(())
    }
}
#[zbus::interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Agent {
    #[allow(clippy::too_many_arguments)]
    async fn begin_authentication(
        &self,
        action_id: String,
        message: String,
        _icon_name: String,
        _details: HashMap<String, String>,
        cookie: String,
        identities: Vec<(String, HashMap<String, OwnedValue>)>,
        #[zbus(header)] header: Header<'_>,
    ) -> zbus::fdo::Result<()> {
        self.sender(&header)?;
        if cookie.is_empty() || cookie.contains(['\0', '\n', '\r']) || cookie.len() > 8192 {
            return Err(zbus::fdo::Error::InvalidArgs("Invalid cookie".into()));
        }
        let users = identity::users(identities);
        if users.is_empty() {
            return Err(zbus::fdo::Error::NotSupported(
                "No supported identity".into(),
            ));
        }
        let stopped = Arc::new(AtomicBool::new(false));
        {
            let mut active = self.pending()?;
            if active.is_some() {
                return Err(zbus::fdo::Error::Failed(
                    "Authentication already active".into(),
                ));
            }
            *active = Some((cookie.clone(), stopped.clone()));
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = stopped.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let mut selected = None;
                if users.len() == 1 {
                    selected = users.first().copied();
                } else {
                    let ui = keyveil_credentials::display::RuneUi::load()
                        .map_err(|_| "Polkit UI unavailable".to_owned())?;
                    let prompt = if keyveil_core::japanese() {
                        format!("{message}\n{action_id}\n認証する UID を {users:?} から入力")
                    } else {
                        format!("{message}\n{action_id}\nSelect authentication UID from {users:?}")
                    };
                    let answer =
                        ui.agent_input("Polkit", &prompt, || worker.load(Ordering::Acquire));
                    if let Some(answer) = answer {
                        selected = answer.expose_secret(|value| {
                            value.parse::<u32>().ok().filter(|uid| users.contains(uid))
                        });
                    }
                }
                let uid = selected.ok_or_else(|| "Authentication cancelled".to_owned())?;
                if worker.load(Ordering::Acquire) {
                    return Err("Authentication cancelled".into());
                }
                native::authenticate(
                    uid,
                    &cookie,
                    format!("{message}\n{action_id}\nUID {uid}"),
                    worker,
                )
            })();
            let _ = tx.send(result);
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(300);
        let result = loop {
            if std::time::Instant::now() >= deadline {
                stopped.store(true, Ordering::Release);
            }
            match rx.try_recv() {
                Ok(result) => break result,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    break Err("Authentication ended".into());
                }
                Err(_) => async_io::Timer::after(Duration::from_millis(20)).await,
            };
        };
        self.pending()?.take();
        if stopped.load(Ordering::Acquire) {
            return Err(zbus::fdo::Error::Failed("Authentication cancelled".into()));
        }
        result.map_err(zbus::fdo::Error::Failed)
    }
    fn cancel_authentication(
        &self,
        cookie: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> zbus::fdo::Result<()> {
        self.sender(&header)?;
        if let Some((current, stop)) = self.pending()?.as_ref()
            && current == cookie
        {
            stop.store(true, Ordering::Release);
        }
        Ok(())
    }
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::var_os("POLKIT_DEBUG").is_some() {
        return Err("Polkit debugging must be disabled".into());
    }
    native::prepare()?;
    let connection = zbus::blocking::Connection::system()?;
    let session_id = std::env::var("XDG_SESSION_ID")?;
    let logind = zbus::blocking::Proxy::new(
        &connection,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;
    let path: zbus::zvariant::OwnedObjectPath = logind.call("GetSession", &(&session_id,))?;
    let session = zbus::blocking::Proxy::new(
        &connection,
        "org.freedesktop.login1",
        path,
        "org.freedesktop.login1.Session",
    )?;
    let (uid, _): (u32, zbus::zvariant::OwnedObjectPath) = session.get_property("User")?;
    if uid != rustix::process::getuid().as_raw()
        || !session.get_property::<bool>("Active")?
        || session.get_property::<bool>("Remote")?
    {
        return Err("An active local session owned by the current user is required".into());
    }
    let bus = zbus::blocking::fdo::DBusProxy::new(&connection)?;
    if !bus.name_has_owner(AUTHORITY.try_into()?)? {
        bus.start_service_by_name(AUTHORITY.try_into()?, 0)?;
    }
    let owner_changes = bus.receive_name_owner_changed()?;
    let authority = bus.get_name_owner(AUTHORITY.try_into()?)?.to_string();
    connection.object_server().at(
        PATH,
        Agent {
            authority: authority.clone(),
            active: Mutex::new(None),
        },
    )?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        AUTHORITY,
        "/org/freedesktop/PolicyKit1/Authority",
        "org.freedesktop.PolicyKit1.Authority",
    )?;
    let subject = (
        "unix-session",
        HashMap::from([(
            "session-id",
            OwnedValue::from(zbus::zvariant::Str::from(session_id)),
        )]),
    );
    // Registration fails if another agent already owns the session.
    proxy.call::<_, _, ()>("RegisterAuthenticationAgent", &(subject, "C", PATH))?;
    let agent = connection.object_server().interface::<_, Agent>(PATH)?;
    let guard = agent.get();
    for signal in owner_changes {
        match signal.args() {
            Ok(args) if args.name().as_str() != AUTHORITY => continue,
            _ => break,
        }
    }
    if let Some((_, stop)) = guard.pending()?.as_ref() {
        stop.store(true, Ordering::Release);
    }
    Err("Polkit authority disconnected".into())
}
fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => {
            eprintln!("keyveil-polkit-agent: unable to register or serve the local session");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poisoned_pending_request_is_cancelled_and_rejected() {
        let stopped = Arc::new(AtomicBool::new(false));
        let agent = Agent {
            authority: ":1.42".into(),
            active: Mutex::new(Some(("cookie".into(), stopped.clone()))),
        };
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = agent.active.lock().unwrap();
            panic!("interrupted request");
        }));
        assert!(
            agent
                .cancel_authentication("cookie", header(":1.42").header())
                .is_err()
        );
        assert!(stopped.load(Ordering::Acquire));
    }
    fn header(sender: &str) -> zbus::Message {
        zbus::Message::method_call(PATH, "CancelAuthentication")
            .unwrap()
            .sender(sender)
            .unwrap()
            .build(&())
            .unwrap()
    }
    #[test]
    fn rejects_non_authority_senders_and_preserves_pending_request() {
        let stop = Arc::new(AtomicBool::new(false));
        let agent = Agent {
            authority: ":1.42".into(),
            active: Mutex::new(Some(("cookie".into(), stop.clone()))),
        };
        assert!(
            agent
                .cancel_authentication("cookie", header(":1.43").header())
                .is_err()
        );
        assert!(!stop.load(Ordering::Acquire));
        agent
            .cancel_authentication("different", header(":1.42").header())
            .unwrap();
        assert!(!stop.load(Ordering::Acquire));
        agent
            .cancel_authentication("cookie", header(":1.42").header())
            .unwrap();
        assert!(stop.load(Ordering::Acquire));
    }
    #[test]
    fn rejects_unsupported_identities_before_opening_ui() {
        let agent = Agent {
            authority: ":1.42".into(),
            active: Mutex::new(None),
        };
        let message = header(":1.42");
        let result = async_io::block_on(agent.begin_authentication(
            "action".into(),
            "message".into(),
            String::new(),
            HashMap::new(),
            "cookie".into(),
            vec![],
            message.header(),
        ));
        assert!(matches!(result, Err(zbus::fdo::Error::NotSupported(_))));
        assert!(agent.active.lock().unwrap().is_none());
    }
    #[test]
    fn private_bus_rejects_spoofing_and_correlates_cancellation() {
        use std::{
            io::{BufRead, BufReader},
            process::{Command, Stdio},
        };
        struct Bus(std::process::Child);
        impl Drop for Bus {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut bus = Bus(Command::new("dbus-daemon")
            .args([
                "--config-file=../daemon/tests/private-session.conf",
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
        let connect = || {
            zbus::blocking::connection::Builder::address(address.trim())
                .unwrap()
                .build()
                .unwrap()
        };
        let authority = connect();
        let agent_connection = connect();
        let stopped = Arc::new(AtomicBool::new(false));
        agent_connection
            .object_server()
            .at(
                PATH,
                Agent {
                    authority: authority.unique_name().unwrap().to_string(),
                    active: Mutex::new(Some(("pending-cookie".into(), stopped.clone()))),
                },
            )
            .unwrap();
        let proxy = |connection: &zbus::blocking::Connection| {
            zbus::blocking::Proxy::new_owned(
                connection.clone(),
                agent_connection.unique_name().unwrap().to_owned(),
                PATH,
                "org.freedesktop.PolicyKit1.AuthenticationAgent",
            )
            .unwrap()
        };
        let attacker = connect();
        assert!(
            proxy(&attacker)
                .call::<_, _, ()>("CancelAuthentication", &("pending-cookie",))
                .is_err()
        );
        assert!(!stopped.load(Ordering::Acquire));
        proxy(&authority)
            .call::<_, _, ()>("CancelAuthentication", &("other-cookie",))
            .unwrap();
        assert!(!stopped.load(Ordering::Acquire));
        proxy(&authority)
            .call::<_, _, ()>("CancelAuthentication", &("pending-cookie",))
            .unwrap();
        assert!(stopped.load(Ordering::Acquire));
        let empty: Vec<(String, HashMap<String, OwnedValue>)> = vec![];
        assert!(
            proxy(&authority)
                .call::<_, _, ()>(
                    "BeginAuthentication",
                    &(
                        "action",
                        "message",
                        "",
                        HashMap::<String, String>::new(),
                        "new-cookie",
                        empty
                    )
                )
                .is_err()
        );
    }
}
