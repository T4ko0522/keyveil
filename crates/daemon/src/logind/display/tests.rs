use super::user::Placement;
use super::*;
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::atomic::AtomicU32,
    time::Instant,
};

const SESSION_PATH: &str = "/org/freedesktop/login1/session/fixture";
const UNIT_PATH: &str = "/org/freedesktop/systemd1/unit/display_2eservice";
const SEAT_PATH: &str = "/org/freedesktop/login1/seat/seat0";
const USER_PATH: &str = "/org/freedesktop/login1/user/fixture";
const USER_UNIT: &str = "user@fixture.service";
const SESSION_UNIT: &str = "session-fixture.scope";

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
    session_lists: AtomicU32,
    login_during_list: AtomicBool,
    remote: AtomicBool,
    tty: AtomicBool,
    lock_on_lookup: AtomicBool,
    other_locks_on_lookup: AtomicBool,
    reload_on_lookup: AtomicBool,
    switched: AtomicBool,
    second_seat: AtomicBool,
    no_seat: AtomicBool,
    scoped: AtomicBool,
    wrong_display: AtomicBool,
    pidfd_unavailable: AtomicBool,
    closing: AtomicBool,
    no_pid_session: AtomicBool,
}

struct Login(Arc<State>);
#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Login {
    fn get_seat(&self, name: &str) -> zbus::fdo::Result<OwnedObjectPath> {
        if name != "seat0" {
            return Err(zbus::fdo::Error::Failed("unknown seat".into()));
        }
        Ok(SEAT_PATH.try_into().unwrap())
    }
    fn get_user(&self, uid: u32) -> zbus::fdo::Result<OwnedObjectPath> {
        if uid != self.0.uid.load(Ordering::Acquire) {
            return Err(zbus::fdo::Error::Failed("unknown user".into()));
        }
        Ok(USER_PATH.try_into().unwrap())
    }
    async fn list_sessions(
        &self,
        #[zbus(connection)] bus: &Connection,
    ) -> Vec<(
        &'static str,
        u32,
        &'static str,
        &'static str,
        OwnedObjectPath,
    )> {
        self.0.session_lists.fetch_add(1, Ordering::Relaxed);
        let uid = self.0.uid.load(Ordering::Acquire);
        let mut rows = vec![
            ("ssh", uid, "fixture", "", "/ssh".try_into().unwrap()),
            (
                "greeter",
                uid ^ 1,
                "other",
                "seat1",
                "/other".try_into().unwrap(),
            ),
        ];
        if !self.0.no_seat.load(Ordering::Acquire) {
            rows.push((
                "fixture",
                uid,
                "fixture",
                "seat0",
                SESSION_PATH.try_into().unwrap(),
            ));
        }
        if self.0.second_seat.load(Ordering::Acquire) {
            rows.push((
                "extra",
                uid,
                "fixture",
                "seat1",
                "/extra".try_into().unwrap(),
            ));
        }
        if self.0.login_during_list.swap(false, Ordering::AcqRel) {
            // The snapshot is complete, but a second login is announced
            // before its reply reaches the broker.
            self.0.second_seat.store(true, Ordering::Release);
            bus.emit_signal(
                None::<&str>,
                ROOT,
                MANAGER,
                "SessionNew",
                &("extra", OwnedObjectPath::try_from("/extra").unwrap()),
            )
            .await
            .unwrap();
        }
        rows
    }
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
        if pid != std::process::id() || self.0.no_pid_session.load(Ordering::Acquire) {
            return Err(zbus::fdo::Error::Failed("unknown process".into()));
        }
        Ok(SESSION_PATH.try_into().unwrap())
    }
    #[zbus(property)]
    fn preparing_for_sleep(&self) -> bool {
        self.0.sleeping.load(Ordering::Acquire)
    }
}
struct Seat(Arc<State>);
#[zbus::interface(name = "org.freedesktop.login1.Seat")]
impl Seat {
    #[zbus(property)]
    fn active_session(&self) -> (&str, OwnedObjectPath) {
        if self.0.switched.load(Ordering::Acquire) {
            return (
                "other",
                "/org/freedesktop/login1/session/other".try_into().unwrap(),
            );
        }
        ("fixture", SESSION_PATH.try_into().unwrap())
    }
}
struct User(Arc<State>);
#[zbus::interface(name = "org.freedesktop.login1.User")]
impl User {
    #[zbus(property)]
    fn display(&self) -> (&str, OwnedObjectPath) {
        if self.0.wrong_display.load(Ordering::Acquire) {
            ("other", "/other".try_into().unwrap())
        } else {
            ("fixture", SESSION_PATH.try_into().unwrap())
        }
    }
    #[zbus(property)]
    fn service(&self) -> &str {
        USER_UNIT
    }
}

struct Session(Arc<State>);
#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl Session {
    #[zbus(property)]
    fn id(&self) -> &str {
        "fixture"
    }
    #[zbus(property)]
    fn seat(&self) -> (&str, OwnedObjectPath) {
        ("seat0", SEAT_PATH.try_into().unwrap())
    }
    #[zbus(property)]
    fn scope(&self) -> &str {
        SESSION_UNIT
    }
    #[zbus(property)]
    fn class(&self) -> &str {
        "user"
    }
    #[zbus(property)]
    fn state(&self) -> &str {
        if self.0.closing.load(Ordering::Acquire) {
            "closing"
        } else {
            "active"
        }
    }
    #[zbus(property)]
    fn user(&self) -> (u32, OwnedObjectPath) {
        (
            self.0.uid.load(Ordering::Acquire),
            USER_PATH.try_into().unwrap(),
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
struct SystemManager(Arc<State>);
#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl SystemManager {
    fn get_unit(&self, name: &str) -> zbus::fdo::Result<OwnedObjectPath> {
        if name != "display.service" {
            return Err(zbus::fdo::Error::Failed("unknown unit".into()));
        }
        Ok(UNIT_PATH.try_into().unwrap())
    }
    #[zbus(name = "GetUnitByPIDFD")]
    async fn get_unit_by_pidfd(
        &self,
        fd: zbus::Fd<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> zbus::fdo::Result<(OwnedObjectPath, String, Vec<u8>)> {
        use std::os::fd::AsRawFd;
        if self.0.pidfd_unavailable.load(Ordering::Acquire) {
            return Err(zbus::fdo::Error::UnknownMethod("no pidfd support".into()));
        }
        if self.0.other_locks_on_lookup.swap(false, Ordering::AcqRel) {
            for _ in 0..256 {
                bus.emit_signal(
                    None::<&str>,
                    "/org/freedesktop/login1/session/other",
                    SESSION,
                    "Lock",
                    &(),
                )
                .await?;
            }
        }
        if self.0.lock_on_lookup.swap(false, Ordering::AcqRel) {
            bus.emit_signal(None::<&str>, SESSION_PATH, SESSION, "Lock", &())
                .await?;
        }
        // Model systemd's lookup from the received kernel handle.
        let info =
            std::fs::read_to_string(format!("/proc/self/fdinfo/{}", fd.as_raw_fd())).unwrap();
        let expected = format!("Pid:\t{}", self.0.pid.load(Ordering::Acquire));
        let unit = if !info.lines().any(|line| line == expected) {
            "unrelated.service"
        } else if self.0.scoped.load(Ordering::Acquire) {
            SESSION_UNIT
        } else {
            USER_UNIT
        };
        Ok((UNIT_PATH.try_into().unwrap(), unit.to_owned(), vec![]))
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
                .serve_at(USER_PATH, User(state.clone()))
                .serve_at(SEAT_PATH, Seat(state.clone()))
                .serve_at(ROOT, Login(state.clone()))
                .serve_at(SESSION_PATH, Session(state.clone()))
                .serve_at(SYSTEMD_ROOT, SystemManager(state.clone()))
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
    fn user(&self) -> Result<DisplaySession, &'static str> {
        self.placed("user-manager")
    }
    fn placed(&self, placement: &str) -> Result<DisplaySession, &'static str> {
        self.state.no_pid_session.store(true, Ordering::Release);
        let uid = rustix::process::geteuid().as_raw();
        DisplaySession::discover_at(uid, &self.address, Placement::parse(placement)?, || {
            Ok(self.display.try_clone().unwrap())
        })
        .map(|(_, guard)| guard)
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

#[test]
fn a_user_display_works_with_only_systemd_and_logind() {
    let fixture = Fixture::new();
    assert!(fixture.user().unwrap().revalidate());
}

#[test]
fn user_manager_requires_a_single_local_active_foreground_login() {
    let f = Fixture::new();
    assert!(f.user().unwrap().active());
    assert!(f.verify().is_err());
    for flag in [
        &f.state.wrong_display,
        &f.state.second_seat,
        &f.state.no_seat,
        &f.state.pidfd_unavailable,
        &f.state.switched,
        &f.state.closing,
        &f.state.remote,
        &f.state.tty,
        &f.state.locked,
        &f.state.inactive,
        &f.state.sleeping,
    ] {
        flag.store(true, Ordering::Release);
        assert!(f.user().is_err());
        flag.store(false, Ordering::Release);
    }
}

#[test]
fn broker_configuration_is_rejected_before_opening_any_endpoint() {
    let uid = rustix::process::geteuid().as_raw();
    for selector in [
        "",
        "user/",
        "user/auto",
        "user/display.service",
        "display.socket",
        "../display.service",
    ] {
        let result = DisplayTarget::parse(selector, "/dev/null/wayland-0")
            .and_then(|target| target.connect(uid));
        let Err(error) = result else {
            panic!("invalid selector was accepted");
        };
        assert_eq!(
            error.kind(),
            io::ErrorKind::PermissionDenied,
            "{selector:?}"
        );
    }
}

#[test]
fn exec_keeps_the_selected_policy_and_the_connected_endpoint() {
    let f = Fixture::new();
    let path = bus_socket(&f);
    let expected = f._bus.0.id();
    for selector in ["desktop.service", "user/session", "user/user-manager"] {
        for invalid in ["", "wayland-1", "/", "/run/../tmp/wayland-1"] {
            assert!(DisplayTarget::parse(selector, invalid).is_err());
        }
        let target = DisplayTarget::parse(selector, path.to_str().unwrap()).unwrap();
        let (argument, endpoint) = target.open_for_exec().unwrap();
        assert_eq!(argument, selector);
        let peer = rustix::net::sockopt::socket_peercred(&endpoint).unwrap();
        assert_eq!(peer.pid.as_raw_nonzero().get() as u32, expected);
    }
}

#[test]
fn an_unprivileged_listener_cannot_supply_a_user_display_to_a_broker() {
    let (endpoint, other) = UnixStream::pair().unwrap();
    let (display, _peer) = UnixStream::pair().unwrap();
    use std::os::fd::AsFd;
    crate::streams::send_one(&other, display.as_fd()).unwrap();
    let uid = rustix::process::geteuid().as_raw();
    assert!(DisplaySession::from_endpoint(endpoint, uid, "user/user-manager").is_err());
    assert!(DisplaySession::verify(&display, uid, "user/user-manager").is_err());
}

#[test]
fn the_diagnostic_identifies_the_unsatisfied_display_condition() {
    let f = Fixture::new();
    assert_eq!(f.placed("session").err(), Some("placement-mismatch"));
    f.state.second_seat.store(true, Ordering::Release);
    assert_eq!(f.user().err(), Some("ambiguous-session"));
    f.state.second_seat.store(false, Ordering::Release);
    f.state.pidfd_unavailable.store(true, Ordering::Release);
    assert_eq!(f.user().err(), Some("unit-unavailable"));
    f.state.pidfd_unavailable.store(false, Ordering::Release);
    f.state.locked.store(true, Ordering::Release);
    assert_eq!(f.user().err(), Some("session-unavailable"));
}

#[test]
fn exactly_the_configured_placement_is_required() {
    let f = Fixture::new();
    assert!(f.placed("session").is_err());
    assert!(f.user().unwrap().revalidate());
    f.state.scoped.store(true, Ordering::Release);
    assert!(f.user().is_err());
    f.state.second_seat.store(true, Ordering::Release);
    assert!(f.placed("session").unwrap().revalidate());
    f.state.wrong_display.store(true, Ordering::Release);
    assert!(f.placed("session").is_err());
    for mode in ["", "niri.service", "user/session", "session\n", "auto"] {
        let result = DisplaySession::diagnose_user(mode, || panic!("invalid placement"));
        assert_eq!(result.err(), Some("invalid-configuration"));
    }
}

// The private bus daemon is a second, independently live listener of our UID.
fn bus_socket(f: &Fixture) -> std::path::PathBuf {
    use zbus::address::{Transport, transport::UnixSocket};
    let address: zbus::Address = f.address.parse().unwrap();
    let Transport::Unix(unix) = address.transport() else {
        panic!()
    };
    let UnixSocket::File(path) = unix.path() else {
        panic!()
    };
    path.to_owned()
}

fn other_listener(f: &Fixture) -> UnixStream {
    UnixStream::connect(bus_socket(f)).unwrap()
}

#[test]
fn credential_dialogs_must_stay_on_the_live_compositor_of_the_operation() {
    let f = Fixture::new();
    let operation = f.user().unwrap();
    let dialog = f.user().unwrap();
    assert!(operation.permits_dialog(&dialog));

    // Both placements pass independently. Their live socket peers still differ.
    let second = Fixture::new();
    let display = other_listener(&second);
    let peer = rustix::net::sockopt::socket_peercred(&display).unwrap();
    second
        .state
        .pid
        .store(peer.pid.as_raw_nonzero().get() as u32, Ordering::Release);
    let (_, replacement) = DisplaySession::discover_at(
        peer.uid.as_raw(),
        &second.address,
        Placement::UserManager,
        || Ok(display),
    )
    .unwrap();
    assert!(replacement.revalidate());
    assert!(!operation.permits_dialog(&replacement));

    f.state.locked.store(true, Ordering::Release);
    assert!(!operation.permits_dialog(&dialog));
}

#[test]
fn the_same_uid_cannot_supply_a_peer_from_an_unrelated_unit() {
    let f = Fixture::new();
    let other = other_listener(&f);
    let peer = rustix::net::sockopt::socket_peercred(&other).unwrap();
    let uid = rustix::process::geteuid().as_raw();
    assert_eq!(peer.uid.as_raw(), uid);
    assert_ne!(peer.pid.as_raw_nonzero().get() as u32, std::process::id());
    assert!(
        DisplaySession::discover_at(uid, &f.address, Placement::UserManager, || Ok(other)).is_err()
    );
    assert!(f.user().unwrap().active());
}

#[test]
fn even_a_short_lock_during_socket_selection_ends_the_request() {
    let f = Fixture::new();
    let uid = rustix::process::geteuid().as_raw();
    let select = || {
        f.signal(SESSION_PATH, SESSION, "Lock", &());
        f.signal(SESSION_PATH, SESSION, "Unlock", &());
        Ok(f.display.try_clone().unwrap())
    };
    assert!(DisplaySession::discover_at(uid, &f.address, Placement::UserManager, select).is_err());
    assert!(f.user().unwrap().revalidate());
}

#[test]
fn a_handoff_cannot_use_a_cached_placement() {
    let f = Fixture::new();
    let guard = f.user().unwrap();
    assert!(guard.revalidate());
    // No signal or wait for the periodic snapshot.
    f.state.scoped.store(true, Ordering::Release);
    assert!(!guard.revalidate());
    f.state.scoped.store(false, Ordering::Release);
    assert!(!guard.active());
    assert!(f.user().unwrap().revalidate());
}

#[test]
fn a_session_change_during_the_final_snapshot_requires_a_fresh_list() {
    let f = Fixture::new();
    let guard = f.user().unwrap();
    f.state.login_during_list.store(true, Ordering::Release);
    assert!(!guard.revalidate());
    f.state.second_seat.store(false, Ordering::Release);
    assert!(!guard.active());
    assert!(f.user().unwrap().revalidate());
}

#[test]
fn a_second_seated_login_revokes_a_shared_manager_until_a_new_request() {
    let f = Fixture::new();
    let guard = f.user().unwrap();
    f.state.second_seat.store(true, Ordering::Release);
    revoked(&guard);
    f.state.second_seat.store(false, Ordering::Release);
    assert!(!guard.revalidate());
    assert!(f.user().unwrap().revalidate());
}

#[test]
fn old_user_requests_cannot_follow_a_new_session_or_bus_owner() {
    let mut f = Fixture::new();
    let next = f.user().unwrap();
    f.signal(
        SEAT_PATH,
        PROPERTIES,
        "PropertiesChanged",
        &(
            "org.freedesktop.login1.Seat",
            std::collections::HashMap::<String, zbus::Variant<'_>>::new(),
            vec!["ActiveSession"],
        ),
    );
    revoked(&next);
    let next = f.user().unwrap();
    f.signal(
        ROOT,
        MANAGER,
        "SessionRemoved",
        &("fixture", OwnedObjectPath::try_from(SESSION_PATH).unwrap()),
    );
    revoked(&next);
    let next = f.user().unwrap();
    zbus::block_on(f.server.release_name(SYSTEMD)).unwrap();
    zbus::block_on(f.server.request_name(SYSTEMD)).unwrap();
    revoked(&next);
    let next = f.user().unwrap();
    f.signal(SESSION_PATH, SESSION, "Lock", &());
    f.signal(SESSION_PATH, SESSION, "Unlock", &());
    revoked(&next);
    let next = f.user().unwrap();
    f._bus.0.kill().unwrap();
    revoked(&next);
}

#[test]
fn short_user_or_session_changes_invalidate_even_after_the_old_value_returns() {
    let f = Fixture::new();
    for (path, interface, property) in [
        (USER_PATH, "org.freedesktop.login1.User", "Display"),
        (USER_PATH, "org.freedesktop.login1.User", "Service"),
        (SESSION_PATH, SESSION, "Scope"),
        (SESSION_PATH, SESSION, "State"),
    ] {
        let guard = f.user().unwrap();
        f.signal(
            path,
            PROPERTIES,
            "PropertiesChanged",
            &(
                interface,
                std::collections::HashMap::<String, zbus::Variant<'_>>::new(),
                vec![property],
            ),
        );
        assert!(!guard.revalidate());
    }
}

#[test]
fn a_lost_user_display_or_pidfd_lookup_is_terminal() {
    let f = Fixture::new();
    let guard = f.user().unwrap();
    f.state.pidfd_unavailable.store(true, Ordering::Release);
    assert!(!guard.revalidate());
    f.state.pidfd_unavailable.store(false, Ordering::Release);
    assert!(!guard.revalidate());
    let guard = f.user().unwrap();
    f.peer.shutdown(std::net::Shutdown::Both).unwrap();
    assert!(!guard.active());
}

#[test]
fn an_initial_lock_also_revokes_the_user_placement_lookup() {
    let f = Fixture::new();
    f.state.lock_on_lookup.store(true, Ordering::Release);
    assert!(f.user().is_err());
    assert!(f.user().unwrap().active());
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
fn a_burst_from_another_login_cannot_block_the_selected_peers_reply() {
    let f = Fixture::new();
    let guard = f.user().unwrap();
    f.state.other_locks_on_lookup.store(true, Ordering::Release);
    assert!(guard.revalidate());
    f.signal(SESSION_PATH, SESSION, "Lock", &());
    revoked(&guard);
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
fn unrelated_login_signals_do_not_request_another_session_list() {
    let f = Fixture::new();
    let start = Instant::now();
    let guard = f.user().unwrap();
    let initial = f.state.session_lists.load(Ordering::Relaxed);
    f.signal(
        "/org/freedesktop/login1/session/other",
        SESSION,
        "Lock",
        &(),
    );
    for (path, interface) in [
        (SESSION_PATH, SESSION),
        (USER_PATH, "org.freedesktop.login1.User"),
        (SEAT_PATH, "org.freedesktop.login1.Seat"),
    ] {
        f.signal(
            path,
            PROPERTIES,
            "PropertiesChanged",
            &(
                interface,
                std::collections::HashMap::<String, zbus::Variant<'_>>::new(),
                vec!["IdleHint"],
            ),
        );
    }
    // A lock on this session ends the observation without a new query.
    f.signal(SESSION_PATH, SESSION, "Lock", &());
    revoked(&guard);
    let extra = f.state.session_lists.load(Ordering::Relaxed) - initial;
    assert!(
        u128::from(extra) <= start.elapsed().as_millis() / POLL_INTERVAL.as_millis(),
        "{extra} extra lookups"
    );
}

#[test]
fn ignored_notifications_do_not_postpone_periodic_revalidation() {
    let f = Fixture::new();
    let guard = f.user().unwrap();
    f.state.second_seat.store(true, Ordering::Release);
    let start = Instant::now();
    while guard.active() {
        assert!(start.elapsed() < Duration::from_secs(2));
        f.signal(SESSION_PATH, SESSION, "Unlock", &());
        thread::sleep(POLL_INTERVAL / 10);
    }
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
fn a_transient_sleep_property_change_revokes_before_handoff() {
    let f = Fixture::new();
    let guard = f.user().unwrap();
    for sleeping in [true, false] {
        f.signal(
            ROOT,
            PROPERTIES,
            "PropertiesChanged",
            &(
                MANAGER,
                std::collections::HashMap::from([(
                    "PreparingForSleep",
                    zbus::Variant::from(sleeping),
                )]),
                Vec::<&str>::new(),
            ),
        );
    }
    assert!(!guard.revalidate());
    assert!(f.user().unwrap().revalidate());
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
