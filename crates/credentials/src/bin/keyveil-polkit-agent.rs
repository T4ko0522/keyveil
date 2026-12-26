#[path = "polkit_agent/channel.rs"]
mod channel;
#[path = "polkit_agent/identity.rs"]
mod identity;
#[path = "polkit_agent/native.rs"]
mod native;
#[path = "polkit_agent/worker.rs"]
mod worker;
use std::{
    collections::HashMap,
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{Arc, Mutex},
    time::Duration,
};
use zbus::{message::Header, zvariant::OwnedValue};
const PATH: &str = "/org/keyveil/AuthenticationAgent";
const AUTHORITY: &str = "org.freedesktop.PolicyKit1";
struct Pending {
    cookie: zeroize::Zeroizing<String>,
    socket: Arc<UnixStream>,
    cancelled: bool,
}
impl Pending {
    fn cancel(&mut self) {
        if !self.cancelled {
            self.cancelled = true;
            let _ = self.socket.shutdown(Shutdown::Both);
        }
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel();
    }
}
struct Agent {
    broker: UnixStream,
    authority: String,
    active: Mutex<Option<Pending>>,
}
impl Agent {
    fn pending(&self) -> zbus::fdo::Result<std::sync::MutexGuard<'_, Option<Pending>>> {
        self.active.lock().map_err(|poisoned| {
            // A partial request is only taken to cancel and discard it. The
            // poisoned state remains unavailable for subsequent requests.
            drop(poisoned.into_inner().take());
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
        let cookie = zeroize::Zeroizing::new(cookie);
        self.sender(&header)?;
        if !worker::valid_cookie(&cookie) {
            return Err(zbus::fdo::Error::InvalidArgs("Invalid cookie".into()));
        }
        let users = identity::users(identities);
        if users.is_empty() {
            return Err(zbus::fdo::Error::NotSupported(
                "No supported identity".into(),
            ));
        }
        let socket = {
            let mut active = self.pending()?;
            if active.is_some() {
                return Err(zbus::fdo::Error::Failed(
                    "Authentication already active".into(),
                ));
            }
            let socket = Arc::new(
                channel::channel(&self.broker)
                    .map_err(|_| zbus::fdo::Error::Failed("Authentication unavailable".into()))?,
            );
            *active = Some(Pending {
                cookie: cookie.clone(),
                socket: socket.clone(),
                cancelled: false,
            });
            socket
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result =
                worker::request(&socket, &users, cookie, &format!("{message}\n{action_id}"));
            let _ = tx.send(result);
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(300);
        let authorized = loop {
            if std::time::Instant::now() >= deadline {
                break false;
            }
            match rx.try_recv() {
                Ok(result) => break result.unwrap_or(false),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break false,
                Err(_) => async_io::Timer::after(Duration::from_millis(20)).await,
            };
        };
        let pending = self
            .pending()?
            .take()
            .ok_or_else(|| zbus::fdo::Error::Failed("Authentication request unavailable".into()))?;
        if !authorized || pending.cancelled {
            return Err(zbus::fdo::Error::Failed(
                "Authentication denied or cancelled".into(),
            ));
        }
        Ok(())
    }
    fn cancel_authentication(
        &self,
        cookie: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> zbus::fdo::Result<()> {
        self.sender(&header)?;
        if let Some(pending) = self.pending()?.as_mut()
            && pending.cookie.as_str() == cookie
        {
            pending.cancel();
        }
        Ok(())
    }
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::var_os("POLKIT_DEBUG").is_some() {
        return Err("Polkit debugging must be disabled".into());
    }
    // SAFETY: main has only hardened this process and checked POLKIT_DEBUG.
    let broker = unsafe { worker::start()? };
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
            broker,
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
    if let Some(pending) = guard.pending()?.as_mut() {
        pending.cancel();
    }
    Err("Polkit authority disconnected".into())
}
fn main() -> std::process::ExitCode {
    if keyveil_credentials::memory::protect().is_err() {
        return std::process::ExitCode::FAILURE;
    }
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
        let (socket, peer) = UnixStream::pair().unwrap();
        let agent = Agent {
            authority: ":1.42".into(),
            broker: UnixStream::pair().unwrap().0,
            active: Mutex::new(Some(Pending {
                cookie: zeroize::Zeroizing::new("cookie".into()),
                socket: Arc::new(socket),
                cancelled: false,
            })),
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
        assert!(channel::cancelled(&peer));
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
        let (socket, stop) = UnixStream::pair().unwrap();
        let agent = Agent {
            authority: ":1.42".into(),
            broker: UnixStream::pair().unwrap().0,
            active: Mutex::new(Some(Pending {
                cookie: zeroize::Zeroizing::new("cookie".into()),
                socket: Arc::new(socket),
                cancelled: false,
            })),
        };
        assert!(
            agent
                .cancel_authentication("cookie", header(":1.43").header())
                .is_err()
        );
        assert!(!channel::cancelled(&stop));
        agent
            .cancel_authentication("different", header(":1.42").header())
            .unwrap();
        assert!(!channel::cancelled(&stop));
        agent
            .cancel_authentication("cookie", header(":1.42").header())
            .unwrap();
        assert!(channel::cancelled(&stop));
    }
    #[test]
    fn rejects_unsupported_identities_before_opening_ui() {
        let agent = Agent {
            authority: ":1.42".into(),
            broker: UnixStream::pair().unwrap().0,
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
        let (socket, stopped) = UnixStream::pair().unwrap();
        agent_connection
            .object_server()
            .at(
                PATH,
                Agent {
                    authority: authority.unique_name().unwrap().to_string(),
                    broker: UnixStream::pair().unwrap().0,
                    active: Mutex::new(Some(Pending {
                        cookie: zeroize::Zeroizing::new("pending-cookie".into()),
                        socket: Arc::new(socket),
                        cancelled: false,
                    })),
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
        assert!(!channel::cancelled(&stopped));
        proxy(&authority)
            .call::<_, _, ()>("CancelAuthentication", &("other-cookie",))
            .unwrap();
        assert!(!channel::cancelled(&stopped));
        proxy(&authority)
            .call::<_, _, ()>("CancelAuthentication", &("pending-cookie",))
            .unwrap();
        assert!(channel::cancelled(&stopped));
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
