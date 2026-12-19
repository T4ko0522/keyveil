//! Private logind fixture. No host lock or session is modified.
use super::*;
use std::io::{BufRead, BufReader};
struct LoginManager;
#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl LoginManager {
    #[zbus(property)]
    fn preparing_for_sleep(&self) -> bool {
        false
    }
    fn get_session(&self, session: &str) -> zbus::zvariant::OwnedObjectPath {
        assert_eq!(session, "fixture");
        "/org/freedesktop/login1/session/fixture"
            .try_into()
            .unwrap()
    }
}
pub(super) struct Session {
    pub address: String,
    _connection: zbus::blocking::Connection,
    _bus: Process,
}
impl Session {
    pub fn start(root: &Path) -> io::Result<Self> {
        fs::create_dir(root.join("bin"))?;
        std::os::unix::fs::symlink(env::current_exe()?, root.join("bin/loginctl"))?;
        let mut bus = Process(
            Command::new("/run/current-system/sw/bin/dbus-daemon")
                .args(["--session", "--nofork", "--print-address=1"])
                .arg(format!(
                    "--address=unix:path={}",
                    root.join("bus.sock").display()
                ))
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?,
        );
        let mut address = String::new();
        BufReader::new(bus.0.stdout.take().unwrap()).read_line(&mut address)?;
        let address = address.trim().to_owned();
        let connection = zbus::blocking::connection::Builder::address(address.as_str())
            .map_err(io::Error::other)?
            .name("org.freedesktop.login1")
            .map_err(io::Error::other)?
            .serve_at("/org/freedesktop/login1", LoginManager)
            .map_err(io::Error::other)?
            .build()
            .map_err(io::Error::other)?;
        Ok(Self {
            address,
            _connection: connection,
            _bus: bus,
        })
    }
}
pub(super) fn loginctl() -> io::Result<()> {
    require(
        env::args().skip(1).collect::<Vec<_>>()
            == [
                "show-session",
                "fixture",
                "--property=LockedHint",
                "--property=Active",
            ],
    )?;
    println!("LockedHint=no\nActive=yes");
    Ok(())
}
pub(super) fn lifecycle(socket: &Path) -> io::Result<()> {
    let mut watch = keyveil_daemon::StatusClient::connect(socket, true)?;
    let timeout = watch.shutdown_handle()?;
    loop {
        timeout.set_read_timeout(Some(Duration::from_secs(3)))?;
        if watch.read()?.state == keyveil_daemon::State::Idle {
            break;
        }
    }
    drop(timeout);
    drop(watch);
    fn request(client: &mut Client, id: &str, kind: Kind) -> io::Result<()> {
        require(
            client.send(&Request::Request {
                id: id.into(),
                kind,
                deadline_ms: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_millis() as u64
                    + 10000,
            })? == Event::Granted { id: id.into() },
        )
    }
    let mut complete = Client::connect(socket)?;
    let id = "KVJ_REQUEST_DUMMY_8472_complete";
    request(&mut complete, id, Kind::Interaction)?;
    require(complete.send(&Request::FinishInteraction { id: id.into() })? == Event::Idle)?;
    drop(complete);
    let mut cancel = Client::connect(socket)?;
    let id = "KVJ_REQUEST_DUMMY_8472_cancel";
    request(&mut cancel, id, Kind::Notification)?;
    require(cancel.send(&Request::Cancel { id: id.into() })? == Event::Revoked { id: id.into() })?;
    require(cancel.send(&Request::Release { id: id.into() })? == Event::Idle)?;
    drop(cancel);
    let mut disconnected = Client::connect(socket)?;
    let id = "KVJ_REQUEST_DUMMY_8472_disconnect";
    request(&mut disconnected, id, Kind::Notification)?;
    let mut next = Client::connect(socket)?;
    let next_id = "KVJ_REQUEST_DUMMY_8472_next";
    require(
        next.send(&Request::Request {
            id: next_id.into(),
            kind: Kind::Interaction,
            deadline_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis() as u64
                + 10000,
        })? == Event::Queued,
    )?;
    drop(disconnected);
    let started = Instant::now();
    loop {
        match next.send(&Request::Poll)? {
            Event::Granted { id } if id == next_id => break,
            Event::Queued => {
                require(started.elapsed() < Duration::from_secs(2))?;
                thread::sleep(Duration::from_millis(10));
            }
            _ => return Err(io::Error::other("unexpected lifecycle result")),
        }
    }
    require(next.send(&Request::FinishInteraction { id: next_id.into() })? == Event::Idle)?;
    Ok(())
}
