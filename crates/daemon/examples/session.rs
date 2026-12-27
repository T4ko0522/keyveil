//! End-to-end probes using Rust fixtures exclusively, with an isolated environment.
#[path = "session/measurements.rs"]
mod measurements;
use keyveil_daemon::{Client, Command as Request, Event, Kind};
use std::{
    env, fs, io,
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}
fn isolated(binary: &Path, root: &Path) -> Command {
    let mut c = Command::new(binary);
    c.env_clear()
        .env("HOME", root)
        .env("XDG_RUNTIME_DIR", root)
        .env("XDG_CONFIG_HOME", root)
        .env("XDG_STATE_HOME", root)
        .env("XDG_CACHE_HOME", root)
        .env("XDG_SESSION_ID", "fixture")
        .env("PATH", root)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    c
}
fn notification_fixture() -> io::Result<()> {
    let root = PathBuf::from(env::var_os("HOME").ok_or(io::ErrorKind::NotFound)?);
    use std::io::{Read, Write};
    if env::args().skip(1).collect::<Vec<_>>() != ["notify"] {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let append = |name| -> io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(root.join(name))?;
        f.write_all(format!("{}\n", std::process::id()).as_bytes())
    };
    append("notification-starts")?;
    io::stdin().read_to_end(&mut Vec::new())?;
    append("notification-ends")?;
    Ok(())
}
fn state(root: &Path, value: &str) -> io::Result<()> {
    fs::write(root.join("session-state-next"), value)?;
    fs::rename(root.join("session-state-next"), root.join("session-state"))
}
fn wait_for(client: &mut Client, expected: Event) -> io::Result<()> {
    let started = Instant::now();
    loop {
        if client.send(&Request::Poll)? == expected {
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(4) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "fixture state transition",
            ));
        }
        thread::sleep(Duration::from_millis(50));
    }
}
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
struct LoginSession(PathBuf);
#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl LoginSession {
    #[zbus(property)]
    fn active(&self) -> zbus::fdo::Result<bool> {
        let state = fs::read_to_string(self.0.join("session-state"))
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        Ok(state.trim() != "inactive")
    }
    #[zbus(property)]
    fn locked_hint(&self) -> zbus::fdo::Result<bool> {
        let state = fs::read_to_string(self.0.join("session-state"))
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        Ok(state.trim() != "unlocked")
    }
}
struct Bus {
    _process: Process,
    connection: zbus::blocking::Connection,
    address: String,
}
impl Bus {
    fn start(root: &Path) -> io::Result<Self> {
        let mut child = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut address)?;
        let address = address.trim().to_owned();
        let connection = zbus::blocking::connection::Builder::address(address.as_str())
            .map_err(io::Error::other)?
            .name("org.freedesktop.login1")
            .map_err(io::Error::other)?
            .serve_at(
                "/org/freedesktop/login1/session/fixture",
                LoginSession(root.to_path_buf()),
            )
            .map_err(io::Error::other)?
            .serve_at("/org/freedesktop/login1", LoginManager)
            .map_err(io::Error::other)?
            .build()
            .map_err(io::Error::other)?;
        Ok(Self {
            _process: Process(child),
            connection,
            address,
        })
    }
    fn locked(&self, locked: bool) -> io::Result<()> {
        let changed =
            std::collections::HashMap::from([("LockedHint", zbus::zvariant::Value::from(locked))]);
        self.connection
            .emit_signal(
                None::<&str>,
                "/org/freedesktop/login1/session/fixture",
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
                &(
                    "org.freedesktop.login1.Session",
                    changed,
                    Vec::<&str>::new(),
                ),
            )
            .map_err(io::Error::other)
    }
    fn sleep(&self, sleeping: bool) -> io::Result<()> {
        self.connection
            .emit_signal(
                None::<&str>,
                "/org/freedesktop/login1",
                "org.freedesktop.login1.Manager",
                "PrepareForSleep",
                &(sleeping,),
            )
            .map_err(io::Error::other)
    }
}
fn probe(daemon: &Path, cli: &Path, measure: bool) -> io::Result<()> {
    let root = env::temp_dir().join(format!("keyveil-session-{}-{}", std::process::id(), now()));
    fs::create_dir(&root)?;
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
    let _scratch = Scratch(root.clone());
    fs::create_dir(root.join("keyveil"))?;
    fs::set_permissions(root.join("keyveil"), fs::Permissions::from_mode(0o700))?;
    let executable = env::current_exe()?;
    fs::create_dir(root.join("bin"))?;
    fs::copy(daemon, root.join("bin/keyveild"))?;
    fs::copy(&executable, root.join("bin/keyveil"))?;
    let waiting = root.join("waiting");
    fs::write(&waiting, "")?;
    fs::write(
        root.join("keyveil/config.toml"),
        format!(
            "[logging]\nlevel='off'\n[touch]\nwaiting_file='{}'\n",
            waiting.display()
        ),
    )?;
    state(&root, "unlocked")?;
    let bus = Bus::start(&root)?;
    let mut child = Process(
        isolated(&root.join("bin/keyveild"), &root)
            .env("DBUS_SYSTEM_BUS_ADDRESS", &bus.address)
            .spawn()?,
    );
    let socket = root.join("keyveil/daemon.sock");
    let start = Instant::now();
    while !socket.exists() {
        if child.0.try_wait()?.is_some() {
            return Err(io::Error::other("fixture daemon exited"));
        }
        if start.elapsed() > Duration::from_secs(5) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    if measure {
        measurements::run(child.0.id(), &root, &socket, &bus)?;
        return measurements::live(&root.join("bin/keyveild"), &root);
    }
    // Binding precedes the initial logind response. Retry only rejected fixture requests.
    let mut client = Client::connect(&socket)?;
    loop {
        let event = client.send(&Request::Request {
            id: "fixture".into(),
            kind: Kind::Interaction,
            deadline_ms: now() + 20000,
        })?;
        if event
            == (Event::Granted {
                id: "fixture".into(),
            })
        {
            break;
        }
        if start.elapsed() > Duration::from_secs(5) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(Duration::from_millis(50));
    }
    let mut subscriber = keyveil_daemon::StatusClient::connect(&socket, true)?;
    assert_eq!(subscriber.read()?.state, keyveil_daemon::State::Active);
    let config_path = root.join("keyveil/config.toml");
    let original = fs::read_to_string(&config_path)?;
    fs::write(
        &config_path,
        format!("{original}\n[agent_sudo]\nuse_auth_cache=true\n"),
    )?;
    assert_eq!(
        Client::connect(&socket)?.send(&Request::Reload)?,
        Event::Reloaded
    );
    assert_eq!(
        client.send(&Request::Poll)?,
        Event::Granted {
            id: "fixture".into()
        }
    );
    fs::write(&config_path, "[logging]\nlevel=\"invalid\"")?;
    assert_eq!(
        Client::connect(&socket)?.send(&Request::Reload)?,
        Event::Rejected
    );
    fs::write(&config_path, original)?;
    bus.locked(true)?;
    bus.locked(false)?;
    let subscription = subscriber.shutdown_handle()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut locked = false;
    let mut revoked = false;
    for _ in 0..8 {
        // StatusClient clears its initial timeout after every successful frame.
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or(io::ErrorKind::TimedOut)?;
        subscription.set_read_timeout(Some(remaining))?;
        match subscriber.read()?.state {
            keyveil_daemon::State::Locked => locked = true,
            keyveil_daemon::State::Revoked if locked => {
                revoked = true;
                break;
            }
            _ => continue,
        }
    }
    assert!(locked && revoked);
    drop(subscription);
    drop(subscriber);
    wait_for(
        &mut client,
        Event::Revoked {
            id: "fixture".into(),
        },
    )?;
    client.send(&Request::Release {
        id: "fixture".into(),
    })?;
    let start = Instant::now();
    loop {
        if client.send(&Request::Request {
            id: "fixture".into(),
            kind: Kind::Interaction,
            deadline_ms: now() + 20000,
        })? == (Event::Granted {
            id: "fixture".into(),
        }) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(4));
        thread::sleep(Duration::from_millis(25));
    }
    println!("short_lock_revokes=true fresh_request_after_short_lock=true");
    bus.sleep(true)?;
    wait_for(
        &mut client,
        Event::Revoked {
            id: "fixture".into(),
        },
    )?;
    let mut other = Client::connect(&socket)?;
    assert_eq!(
        other.send(&Request::Request {
            id: "sleep".into(),
            kind: Kind::Interaction,
            deadline_ms: now() + 10000
        })?,
        Event::Rejected
    );
    // Poll for over one former polling interval to verify sleep cannot be cleared by the active session snapshot.
    for _ in 0..25 {
        assert_eq!(
            client.send(&Request::Poll)?,
            Event::Revoked {
                id: "fixture".into()
            }
        );
        assert_eq!(
            other.send(&Request::Request {
                id: "sleep".into(),
                kind: Kind::Interaction,
                deadline_ms: now() + 10000
            })?,
            Event::Rejected
        );
        thread::sleep(Duration::from_millis(50));
    }
    bus.sleep(false)?;
    client.send(&Request::Release {
        id: "fixture".into(),
    })?;
    let start = Instant::now();
    loop {
        if client.send(&Request::Request {
            id: "fixture".into(),
            kind: Kind::Interaction,
            deadline_ms: now() + 20000,
        })? == (Event::Granted {
            id: "fixture".into(),
        }) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(4));
        thread::sleep(Duration::from_millis(25));
    }
    println!("sleep_revokes=true sleeping_rejects=true resume_accepts_fresh=true");
    let held = fs::File::open(&waiting)?;
    wait_notification(&root, 1, 0, &mut client)?;
    state(&root, "locked")?;
    wait_for(
        &mut client,
        Event::Revoked {
            id: "fixture".into(),
        },
    )?;
    println!("lock_revokes=true");
    wait_notification(&root, 1, 1, &mut client)?;
    println!("lock_stops_notification=true");
    state(&root, "unlocked")?;
    for _ in 0..30 {
        assert_eq!(
            client.send(&Request::Poll)?,
            Event::Revoked {
                id: "fixture".into()
            }
        );
        thread::sleep(Duration::from_millis(50));
    }
    client.send(&Request::Release {
        id: "fixture".into(),
    })?;
    let unlocked = Instant::now();
    loop {
        if client.send(&Request::Request {
            id: "new".into(),
            kind: Kind::Interaction,
            deadline_ms: now() + 10000,
        })? == (Event::Granted { id: "new".into() })
        {
            break;
        }
        if unlocked.elapsed() > Duration::from_secs(4) {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "unlock acceptance"));
        }
        thread::sleep(Duration::from_millis(25));
    }
    println!("unlock_no_replay=true fresh_request_after_unlock=true");
    assert_eq!(notification_counts(&root)?, (1, 1));
    drop(held);
    thread::sleep(Duration::from_millis(100));
    let held = fs::File::open(&waiting)?;
    wait_notification(&root, 2, 1, &mut client)?;
    drop(held);
    wait_notification(&root, 2, 2, &mut client)?;
    println!(
        "notification_unlock_no_replay=true fresh_wait_after_unlock=true close_stops_notification=true"
    );
    state(&root, "inactive")?;
    wait_for(&mut client, Event::Revoked { id: "new".into() })?;
    println!("inactive_revokes=true");
    assert_eq!(
        client.send(&Request::Release { id: "new".into() })?,
        Event::Idle
    );
    drop(client);
    let doctor = isolated(cli, &root)
        .env("DBUS_SYSTEM_BUS_ADDRESS", &bus.address)
        .args(["doctor", "--json"])
        .stdout(Stdio::piped())
        .output()?;
    assert_eq!(doctor.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&doctor.stdout)?;
    assert_eq!(report["daemon"], "locked");
    assert_eq!(report["logind"], "locked_or_inactive");
    assert_eq!(report["touch.waiting_file"], "available");
    println!("doctor_detects_inactive_session=true");
    let mut client = Client::connect(&socket)?;
    state(&root, "unlocked")?;
    let started = Instant::now();
    loop {
        if client.send(&Request::Request {
            id: "lost-bus".into(),
            kind: Kind::Interaction,
            deadline_ms: now() + 10000,
        })? == (Event::Granted {
            id: "lost-bus".into(),
        }) {
            break;
        }
        if started.elapsed() > Duration::from_secs(4) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(Duration::from_millis(25));
    }
    drop(bus);
    wait_for(
        &mut client,
        Event::Revoked {
            id: "lost-bus".into(),
        },
    )?;
    assert_eq!(
        Client::connect(&socket)?.send(&Request::Request {
            id: "missing-logind".into(),
            kind: Kind::Interaction,
            deadline_ms: now() + 10000,
        })?,
        Event::Rejected
    );
    println!("lost_logind_revokes=true missing_logind_rejects=true");
    drop(client);
    child.0.kill()?;
    child.0.wait()?;
    assert!(!Path::new(&format!("/proc/{}", child.0.id())).exists());
    println!("daemon_reaped=true");
    Ok(())
}
fn notification_counts(root: &Path) -> io::Result<(usize, usize)> {
    let count = |name| match fs::read_to_string(root.join(name)) {
        Ok(s) => Ok(s.lines().count()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(e),
    };
    Ok((count("notification-starts")?, count("notification-ends")?))
}
fn wait_notification(
    root: &Path,
    starts: usize,
    ends: usize,
    client: &mut Client,
) -> io::Result<()> {
    let start = Instant::now();
    loop {
        client.send(&Request::Poll)?;
        if notification_counts(root)? == (starts, ends)
            && (ends == 0
                || fs::read_to_string(root.join("notification-ends"))?
                    .lines()
                    .all(|pid| !Path::new(&format!("/proc/{pid}")).exists()))
        {
            return Ok(());
        }
        if start.elapsed() > Duration::from_secs(4) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "notification lifecycle",
            ));
        }
        thread::sleep(Duration::from_millis(25));
    }
}
fn main() -> io::Result<()> {
    let name = env::args_os()
        .next()
        .and_then(|s| {
            PathBuf::from(s)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
        })
        .unwrap_or_default();
    if name == "keyveil" {
        return notification_fixture();
    }
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() != 2 && !(args.len() == 3 && args[2] == "--measure") {
        return Err(io::Error::other(
            "usage: session /absolute/keyveild /absolute/keyveil [--measure]",
        ));
    }
    probe(
        &fs::canonicalize(&args[0])?,
        &fs::canonicalize(&args[1])?,
        args.len() == 3,
    )
}
