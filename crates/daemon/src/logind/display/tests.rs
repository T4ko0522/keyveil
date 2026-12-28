use super::*;
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::atomic::AtomicU32,
    time::Instant,
};

const SESSION_PATH: &str = "/org/freedesktop/login1/session/fixture";
const UNIT_PATH: &str = "/org/freedesktop/systemd1/unit/display_2eservice";

struct Bus(Child);
impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Default)]
struct State {
    pid: AtomicU32,
    uid: AtomicU32,
    locked: AtomicBool,
    inactive: AtomicBool,
    sleeping: AtomicBool,
    remote: AtomicBool,
    tty: AtomicBool,
    lock_on_lookup: AtomicBool,
    reload_on_lookup: AtomicBool,
}

struct Login(Arc<State>);
#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Login {
    #[zbus(name = "GetSessionByPID")]
    async fn get_session_by_pid(
        &self,
        pid: u32,
        #[zbus(connection)] bus: &Connection,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        if self.0.lock_on_lookup.swap(false, Ordering::AcqRel) {
            bus.emit_signal(None::<&str>, SESSION_PATH, SESSION, "Lock", &())
                .await?;
        }
        if self.0.reload_on_lookup.swap(false, Ordering::AcqRel) {
            // A NixOS switch broadcasts unit changes while the snapshot is
            // waiting for its reply. None concerns the selected compositor.
            for _ in 0..512 {
                bus.emit_signal(
                    None::<&str>,
                    SYSTEMD_ROOT,
                    SYSTEMD_MANAGER,
                    "Reloading",
                    &true,
                )
                .await?;
            }
        }
        if pid != std::process::id() {
            return Err(zbus::fdo::Error::Failed("unknown process".into()));
        }
        Ok(SESSION_PATH.try_into().unwrap())
    }
    #[zbus(property)]
    fn preparing_for_sleep(&self) -> bool {
        self.0.sleeping.load(Ordering::Acquire)
    }
}
struct Session(Arc<State>);
#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl Session {
    #[zbus(property)]
    fn user(&self) -> (u32, OwnedObjectPath) {
        (
            self.0.uid.load(Ordering::Acquire),
            "/org/freedesktop/login1/user/fixture".try_into().unwrap(),
        )
    }
    #[zbus(property, name = "Type")]
    fn kind(&self) -> &str {
        if self.0.tty.load(Ordering::Acquire) {
            "tty"
        } else {
            "wayland"
        }
    }
    #[zbus(property)]
    fn active(&self) -> bool {
        !self.0.inactive.load(Ordering::Acquire)
    }
    #[zbus(property)]
    fn locked_hint(&self) -> bool {
        self.0.locked.load(Ordering::Acquire)
    }
    #[zbus(property)]
    fn remote(&self) -> bool {
        self.0.remote.load(Ordering::Acquire)
    }
}
struct SystemManager;
#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl SystemManager {
    fn get_unit(&self, name: &str) -> zbus::fdo::Result<OwnedObjectPath> {
        if name != "display.service" {
            return Err(zbus::fdo::Error::Failed("unknown unit".into()));
        }
        Ok(UNIT_PATH.try_into().unwrap())
    }
    fn subscribe(&self) {}
}
struct SystemService(Arc<State>);
#[zbus::interface(name = "org.freedesktop.systemd1.Service")]
impl SystemService {
    #[zbus(property, name = "MainPID")]
    fn main_pid(&self) -> u32 {
        self.0.pid.load(Ordering::Acquire)
    }
}
struct SystemUnit;
#[zbus::interface(name = "org.freedesktop.systemd1.Unit")]
impl SystemUnit {
    #[zbus(property)]
    fn active_state(&self) -> &str {
        "active"
    }
}
struct Fixture {
    _bus: Bus,
    address: String,
    state: Arc<State>,
    server: Connection,
    display: UnixStream,
    peer: UnixStream,
}
impl Fixture {
    fn new() -> Self {
        let mut bus = Bus(Command::new("dbus-daemon")
            .args([
                "--config-file=tests/private-session.conf",
                "--nofork",
                "--print-address=1",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap());
        let address = BufReader::new(bus.0.stdout.take().unwrap())
            .lines()
            .next()
            .expect("private dbus-daemon exited before reporting its address")
            .unwrap();
        let state = Arc::new(State::default());
        state.pid.store(std::process::id(), Ordering::Release);
        state
            .uid
            .store(rustix::process::geteuid().as_raw(), Ordering::Release);
        let server = zbus::block_on(
            zbus::connection::Builder::address(address.parse::<zbus::Address>().unwrap())
                .name(SERVICE)
                .name(SYSTEMD)
                .serve_at(ROOT, Login(state.clone()))
                .serve_at(SESSION_PATH, Session(state.clone()))
                .serve_at(SYSTEMD_ROOT, SystemManager)
                .serve_at(UNIT_PATH, SystemService(state.clone()))
                .serve_at(UNIT_PATH, SystemUnit)
                .build(),
        )
        .unwrap();
        let (display, peer) = UnixStream::pair().unwrap();
        Self {
            _bus: bus,
            address,
            state,
            server,
            display,
            peer,
        }
    }
    fn verify(&self) -> io::Result<DisplaySession> {
        DisplaySession::verify_at(
            &self.display,
            rustix::process::geteuid().as_raw(),
            "display.service",
            &self.address,
        )
    }
    fn signal<B: serde::ser::Serialize + zbus::zvariant::DynamicType>(
        &self,
        path: &str,
        interface: &str,
        name: &str,
        body: &B,
    ) {
        zbus::block_on(
            self.server
                .emit_signal(None::<&str>, path, interface, name, body),
        )
        .unwrap();
    }
}

fn revoked(guard: &DisplaySession) {
    let start = Instant::now();
    while guard.active() {
        assert!(start.elapsed() < Duration::from_secs(2));
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn display_requires_the_expected_uid_and_a_system_service() {
    let (display, _peer) = UnixStream::pair().unwrap();
    let uid = rustix::process::geteuid().as_raw();
    assert!(DisplaySession::verify(&display, uid.wrapping_add(1), "display.service").is_err());
    for unit in [
        "",
        "../display.service",
        "display.socket",
        "display\n.service",
    ] {
        assert!(DisplaySession::verify(&display, uid, unit).is_err());
    }
}

#[test]
fn an_unrelated_systemd_burst_cannot_starve_the_display_snapshot() {
    let fixture = Fixture::new();
    fixture
        .state
        .reload_on_lookup
        .store(true, Ordering::Release);
    let guard = fixture.verify().unwrap();
    assert!(guard.active());
    fixture.signal(SESSION_PATH, SESSION, "Lock", &());
    revoked(&guard);
}

#[test]
fn republishing_the_same_compositor_properties_during_reload_keeps_the_guard() {
    let fixture = Fixture::new();
    let guard = fixture.verify().unwrap();
    for (interface, key, value) in [
        (
            SYSTEMD_SERVICE,
            "MainPID",
            zbus::Variant::from(std::process::id()),
        ),
        (SYSTEMD_UNIT, "ActiveState", zbus::Variant::from("active")),
    ] {
        fixture.signal(
            UNIT_PATH,
            PROPERTIES,
            "PropertiesChanged",
            &(
                interface,
                std::collections::HashMap::from([(key, value)]),
                Vec::<&str>::new(),
            ),
        );
    }
    thread::sleep(Duration::from_millis(250));
    assert!(guard.active());
    // An intervening change is final even if the next snapshot matches.
    fixture.signal(
        UNIT_PATH,
        PROPERTIES,
        "PropertiesChanged",
        &(
            SYSTEMD_SERVICE,
            std::collections::HashMap::from([("MainPID", zbus::Variant::from(0u32))]),
            Vec::<&str>::new(),
        ),
    );
    revoked(&guard);
}

#[test]
fn unrelated_properties_do_not_end_a_valid_request() {
    let fixture = Fixture::new();
    let guard = fixture.verify().unwrap();
    fixture.signal(
        SESSION_PATH,
        PROPERTIES,
        "PropertiesChanged",
        &(
            SESSION,
            std::collections::HashMap::<String, zbus::Variant<'_>>::new(),
            vec!["IdleHint"],
        ),
    );
    thread::sleep(Duration::from_millis(200));
    assert!(guard.active());
}

#[test]
fn only_the_selected_compositor_and_local_unlocked_session_are_accepted() {
    let fixture = Fixture::new();
    let state = &fixture.state;
    state.pid.store(std::process::id() + 1, Ordering::Release);
    assert!(fixture.verify().is_err());
    state.pid.store(std::process::id(), Ordering::Release);
    state.uid.store(
        rustix::process::geteuid().as_raw().wrapping_add(1),
        Ordering::Release,
    );
    assert!(fixture.verify().is_err());
    state
        .uid
        .store(rustix::process::geteuid().as_raw(), Ordering::Release);
    for field in [
        &state.locked,
        &state.inactive,
        &state.sleeping,
        &state.remote,
        &state.tty,
    ] {
        field.store(true, Ordering::Release);
        assert!(fixture.verify().is_err());
        field.store(false, Ordering::Release);
    }
    assert!(fixture.verify().unwrap().active());
}

#[test]
fn a_short_lock_invalidates_the_old_request_after_unlock() {
    let fixture = Fixture::new();
    let guard = fixture.verify().unwrap();
    fixture.signal(SESSION_PATH, SESSION, "Lock", &());
    fixture.signal(SESSION_PATH, SESSION, "Unlock", &());
    revoked(&guard);
    assert!(!guard.active());
    assert!(fixture.verify().unwrap().active());
}

#[test]
fn a_short_inactive_transition_and_sleep_invalidate_without_revival() {
    let fixture = Fixture::new();
    for name in ["Active", "LockedHint"] {
        let guard = fixture.verify().unwrap();
        fixture.signal(
            SESSION_PATH,
            PROPERTIES,
            "PropertiesChanged",
            &(
                SESSION,
                std::collections::HashMap::<String, zbus::Variant<'_>>::new(),
                vec![name],
            ),
        );
        revoked(&guard);
        assert!(!guard.active());
    }
    let guard = fixture.verify().unwrap();
    fixture.signal(ROOT, MANAGER, "PrepareForSleep", &true);
    fixture.signal(ROOT, MANAGER, "PrepareForSleep", &false);
    revoked(&guard);
    assert!(fixture.verify().unwrap().active());
}

#[test]
fn snapshots_and_display_disconnects_revoke_even_without_a_signal() {
    let fixture = Fixture::new();
    let guard = fixture.verify().unwrap();
    fixture.state.locked.store(true, Ordering::Release);
    revoked(&guard);
    fixture.state.locked.store(false, Ordering::Release);
    assert!(!guard.active());
    let guard = fixture.verify().unwrap();
    fixture.peer.shutdown(std::net::Shutdown::Both).unwrap();
    revoked(&guard);
    assert!(fixture.verify().is_err());
}

#[test]
fn service_ownership_loss_and_bus_disconnect_revoke() {
    let mut fixture = Fixture::new();
    let guard = fixture.verify().unwrap();
    zbus::block_on(fixture.server.release_name(SERVICE)).unwrap();
    revoked(&guard);
    zbus::block_on(fixture.server.request_name(SERVICE)).unwrap();
    assert!(!guard.active());
    let guard = fixture.verify().unwrap();
    fixture._bus.0.kill().unwrap();
    revoked(&guard);
}

#[test]
fn other_bus_clients_cannot_invalidate_the_selected_session() {
    let fixture = Fixture::new();
    let guard = fixture.verify().unwrap();
    let other = zbus::block_on(
        zbus::connection::Builder::address(fixture.address.parse::<zbus::Address>().unwrap())
            .build(),
    )
    .unwrap();
    zbus::block_on(other.emit_signal(None::<&str>, SESSION_PATH, SESSION, "Lock", &())).unwrap();
    thread::sleep(Duration::from_millis(200));
    assert!(guard.active());
}

#[test]
fn a_lock_during_the_initial_snapshot_is_not_lost() {
    let fixture = Fixture::new();
    fixture.state.lock_on_lookup.store(true, Ordering::Release);
    assert!(fixture.verify().is_err());
    assert!(fixture.verify().unwrap().active());
}

#[test]
fn a_replaced_main_process_cannot_keep_an_existing_guard() {
    let fixture = Fixture::new();
    let guard = fixture.verify().unwrap();
    fixture
        .state
        .pid
        .store(std::process::id() + 1, Ordering::Release);
    revoked(&guard);
    fixture
        .state
        .pid
        .store(std::process::id(), Ordering::Release);
    assert!(!guard.active());
    assert!(fixture.verify().unwrap().active());
}
