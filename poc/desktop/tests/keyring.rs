//! Private-bus tests; only public dummy inputs, never desktop credentials.
#[path = "keyring/real_gcr.rs"]
mod real_gcr;
#[test]
fn owner_conflict_release_and_recovery_on_private_bus() {
    let bus = PrivateBus::start();
    let first = bus.connect();
    let next = bus.connect();
    assert!(register(&first));
    assert!(!register(&next));
    assert!(zbus::block_on(first.release_name(NAME)).unwrap());
    assert!(register(&next));
    assert!(zbus::block_on(next.release_name(NAME)).unwrap());
    assert!(register(&first));
}

#[test]
fn only_the_current_callback_can_finish_once() {
    let bus = PrivateBus::start();
    let caller = bus.connect();
    let other = bus.connect();
    let service = bus.connect();
    for kind in [Kind::Unlock, Kind::Create, Kind::Confirm] {
        let mut pending = Pending::new(&caller, "/test/one", kind);
        assert!(!pending.finish(&service, &other, "/test/one", kind));
        assert!(!pending.finish(&service, &caller, "/test/two", kind));
        assert!(pending.finish(&service, &caller, "/test/one", kind));
        assert!(!pending.finish(&service, &caller, "/test/one", kind));
        let mut locked = Pending::new(&caller, "/test/one", kind);
        locked.invalidate();
        assert!(!locked.finish(&service, &caller, "/test/one", kind));
    }
    let mut gone = Pending::new(&caller, "/test/one", Kind::Unlock);
    zbus::block_on(caller.close()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while gone.live(&service) {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!gone.live(&service));
}

use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
};
use zbus::{
    Connection,
    connection::Builder,
    fdo::{DBusProxy, RequestNameFlags, RequestNameReply},
};

const NAME: &str = "org.gnome.keyring.SystemPrompter";
struct PrivateBus {
    child: Child,
    address: String,
    _root: tempfile::TempDir,
}
impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl PrivateBus {
    fn start() -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut child = Command::new("dbus-daemon")
            .arg(concat!(
                "--config-file=",
                env!("CARGO_MANIFEST_DIR"),
                "/../../crates/daemon/tests/private-session.conf"
            ))
            .args(["--nofork", "--print-address=1"])
            .arg(format!(
                "--address=unix:path={}",
                root.path().join("bus").display()
            ))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        Self {
            child,
            address,
            _root: root,
        }
    }
    fn connect(&self) -> Connection {
        zbus::block_on(Builder::address(self.address.trim()).build()).unwrap()
    }
}
fn register(bus: &Connection) -> bool {
    matches!(
        zbus::block_on(bus.request_name_with_flags(NAME, RequestNameFlags::DO_NOT_QUEUE)),
        Ok(RequestNameReply::PrimaryOwner)
    )
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Kind {
    Unlock,
    Create,
    Confirm,
}
struct Pending {
    sender: String,
    callback: String,
    kind: Kind,
    active: bool,
}
impl Pending {
    fn new(caller: &Connection, path: &str, kind: Kind) -> Self {
        Self {
            sender: caller.unique_name().unwrap().to_string(),
            callback: path.into(),
            kind,
            active: true,
        }
    }
    fn invalidate(&mut self) {
        self.active = false;
    }
    fn live(&mut self, service: &Connection) -> bool {
        self.active &= zbus::block_on(DBusProxy::new(service))
            .and_then(|proxy| {
                zbus::block_on(proxy.name_has_owner(self.sender.as_str().try_into().unwrap()))
                    .map_err(Into::into)
            })
            .unwrap_or(false);
        self.active
    }
    fn finish(
        &mut self,
        service: &Connection,
        caller: &Connection,
        path: &str,
        kind: Kind,
    ) -> bool {
        if !self.live(service)
            || caller.unique_name().unwrap().as_str() != self.sender
            || self.callback != path
            || kind != self.kind
        {
            return false;
        }
        self.invalidate();
        true
    }
}
