//! Notification probes on private D-Bus, optionally with an isolated headless compositor.
//! Set KEYVEIL_TEST_NOTIFICATION_ICON_URI to the expected image-path for packaged daemons.
#[path = "notifications/openpgp.rs"]
mod openpgp;
#[path = "notifications/real.rs"]
mod real;
use keyveil_daemon::{Client, Command as Request, Event, State, StatusClient};
use std::{
    collections::HashMap,
    env, fs,
    io::{self, BufRead, BufReader, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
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
#[derive(Debug, PartialEq)]
enum Notification {
    Shown(u32),
    Closed(u32),
}
struct Server {
    events: mpsc::Sender<Notification>,
    next: AtomicU32,
}
#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app: &str,
        replaces: u32,
        icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: HashMap<String, zbus::zvariant::OwnedValue>,
        expire: i32,
    ) -> u32 {
        assert_eq!(
            (app, replaces, icon, summary, body, expire),
            (
                "Keyveil",
                0,
                "keyveil",
                "Keyveil",
                "Waiting for a security key touch",
                0
            )
        );
        assert!(actions.is_empty());
        let image_path = env::var("KEYVEIL_TEST_NOTIFICATION_ICON_URI").ok();
        assert_eq!(hints.len(), if image_path.is_some() { 2 } else { 1 });
        assert_eq!(
            hints
                .get("image-path")
                .and_then(|v| <&str>::try_from(v).ok()),
            image_path.as_deref()
        );
        assert_eq!(
            hints
                .get("suppress-sound")
                .and_then(|v| bool::try_from(v).ok()),
            Some(true)
        );
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        self.events.send(Notification::Shown(id)).unwrap();
        id
    }
    fn close_notification(&self, id: u32) {
        self.events.send(Notification::Closed(id)).unwrap();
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
fn directory(path: &Path) -> io::Result<()> {
    fs::create_dir(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}
fn wait_event(events: &mpsc::Receiver<Notification>, expected: Notification) -> io::Result<()> {
    let actual = events
        .recv_timeout(Duration::from_secs(5))
        .map_err(io::Error::other)?;
    assert_eq!(actual, expected);
    Ok(())
}
fn probe(daemon: &Path) -> io::Result<()> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = Scratch(env::temp_dir().join(format!(
        "keyveil-notifications-{}-{stamp}",
        std::process::id()
    )));
    directory(&root.0)?;
    directory(&root.0.join("keyveil"))?;
    directory(&root.0.join("bin"))?;
    let executable = env::current_exe()?;
    fs::copy(daemon, root.0.join("bin/keyveild"))?;
    fs::copy(&executable, root.0.join("bin/keyveil"))?;
    for name in ["canberra-gtk-play", "spd-say"] {
        fs::hard_link(root.0.join("bin/keyveil"), root.0.join("bin").join(name))?;
    }
    let waiting = root.0.join("private-waiting-marker");
    fs::write(&waiting, "")?;
    let config = root.0.join("keyveil/config.toml");
    let base = format!(
        "[logging]\nlevel='off'\n[touch]\nwaiting_file='{}'\n",
        waiting.display()
    );
    fs::write(
        &config,
        format!("{base}\n[notifications]\nwaiting_after_seconds=1\nsound=true\nspeech=true\n"),
    )?;
    let mut bus = Process(
        Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .arg(format!(
                "--address=unix:path={}",
                root.0.join("bus.sock").display()
            ))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let mut address = String::new();
    BufReader::new(bus.0.stdout.take().unwrap()).read_line(&mut address)?;
    let address = address.trim();
    let (sender, events) = mpsc::channel();
    let connection = zbus::blocking::connection::Builder::address(address)
        .map_err(io::Error::other)?
        .name("org.freedesktop.Notifications")
        .map_err(io::Error::other)?
        .name("org.freedesktop.login1")
        .map_err(io::Error::other)?
        .serve_at(
            "/org/freedesktop/Notifications",
            Server {
                events: sender,
                next: AtomicU32::new(1),
            },
        )
        .map_err(io::Error::other)?
        .serve_at(
            "/org/freedesktop/login1/session/fixture",
            keyveil_daemon_poc::fixture::LoginSession,
        )
        .map_err(io::Error::other)?
        .serve_at("/org/freedesktop/login1", LoginManager)
        .map_err(io::Error::other)?
        .build()
        .map_err(io::Error::other)?;
    let mut daemon = Process(
        Command::new(root.0.join("bin/keyveild"))
            .env_clear()
            .env("HOME", &root.0)
            .env("XDG_CONFIG_HOME", &root.0)
            .env("XDG_RUNTIME_DIR", &root.0)
            .env("XDG_SESSION_ID", "fixture")
            .env("DBUS_SYSTEM_BUS_ADDRESS", address)
            .env("DBUS_SESSION_BUS_ADDRESS", address)
            .env("PATH", root.0.join("bin"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let socket = root.0.join("keyveil/daemon.sock");
    let started = Instant::now();
    loop {
        if socket.exists()
            && StatusClient::connect(&socket, false)
                .and_then(|mut client| client.read())
                .is_ok_and(|s| s.state == State::Idle)
        {
            break;
        }
        if daemon.0.try_wait()?.is_some() || started.elapsed() > Duration::from_secs(5) {
            return Err(io::Error::other("isolated daemon startup"));
        }
        thread::sleep(Duration::from_millis(25));
    }
    // Wait for the file watcher to be installed, then exercise a real open/close.
    thread::sleep(Duration::from_millis(100));
    let held = fs::File::open(&waiting)?;
    wait_event(&events, Notification::Shown(1))?;
    assert_eq!(fs::read_to_string(root.0.join("cues"))?, "sound\nspeech\n");
    drop(held);
    wait_event(&events, Notification::Closed(1))?;
    println!(
        "private_bus_waiting_notify=true waiting_end_closes_same_id=true payload_is_public_only=true"
    );
    let held = fs::File::open(&waiting)?;
    wait_event(&events, Notification::Shown(2))?;
    assert_eq!(
        fs::read_to_string(root.0.join("cues"))?,
        "sound\nspeech\nsound\nspeech\n"
    );
    fs::write(&config, &base)?;
    assert_eq!(
        Client::connect(&socket)?.send(&Request::Reload)?,
        Event::Reloaded
    );
    wait_event(&events, Notification::Closed(2))?;
    assert!(matches!(
        events.recv_timeout(Duration::from_millis(1200)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    drop(held);
    println!(
        "reload_disabling_notifications_closes_same_id=true disabled_notification_not_resent=true"
    );
    let started = Instant::now();
    loop {
        let pids = fs::read_to_string(root.0.join("helper-pids"))?;
        if pids.lines().count() == 2
            && pids
                .lines()
                .all(|pid| !Path::new(&format!("/proc/{pid}")).exists())
        {
            break;
        }
        if started.elapsed() > Duration::from_secs(5) {
            return Err(io::Error::other("notification helper not reaped"));
        }
        thread::sleep(Duration::from_millis(25));
    }
    openpgp::probe(&root.0, &config, &waiting, &socket, &connection)?;
    let daemon_pid = daemon.0.id();
    let bus_pid = bus.0.id();
    drop(daemon);
    drop(connection);
    drop(bus);
    assert!(!Path::new(&format!("/proc/{daemon_pid}")).exists());
    assert!(!Path::new(&format!("/proc/{bus_pid}")).exists());
    println!("daemon_private_bus_and_notification_helpers_reaped=true");
    Ok(())
}
fn main() -> io::Result<()> {
    let name = env::args_os()
        .next()
        .and_then(|p| PathBuf::from(p).file_name().map(|s| s.to_owned()));
    if let Some(binary @ ("canberra-gtk-play" | "spd-say")) =
        name.as_deref().and_then(|s| s.to_str())
    {
        let args = env::args().skip(1).collect::<Vec<_>>();
        let cue = if binary == "spd-say" {
            assert_eq!(
                args,
                [
                    "--application-name",
                    "Keyveil",
                    "--",
                    "Waiting for a security key touch"
                ]
            );
            "speech"
        } else {
            assert_eq!(args, ["--id", "message-new-instant"]);
            "sound"
        };
        let root = PathBuf::from(env::var_os("HOME").ok_or(io::ErrorKind::NotFound)?);
        return writeln!(
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(root.join("cues"))?,
            "{cue}"
        );
    }
    if name.as_deref() == Some(std::ffi::OsStr::new("keyveil")) {
        if env::args().skip(1).collect::<Vec<_>>() == ["notify", "--openpgp"] {
            return openpgp::helper();
        }
        assert_eq!(env::args().skip(1).collect::<Vec<_>>(), ["notify"]);
        let root = PathBuf::from(env::var_os("HOME").ok_or(io::ErrorKind::NotFound)?);
        if root.join("helper.sock").exists() {
            return openpgp::helper();
        }
        writeln!(
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(root.join("helper-pids"))?,
            "{}",
            std::process::id()
        )?;
        io::copy(&mut io::stdin(), &mut io::sink())?;
        return Ok(());
    }
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    if args.first().is_some_and(|arg| arg == "--real") {
        let paths = args[1..]
            .iter()
            .map(fs::canonicalize)
            .collect::<io::Result<Vec<_>>>()?;
        return real::probe(&paths);
    }
    if args.len() != 1 {
        return Err(io::Error::other(
            "usage: notifications keyveild | --real keyveild sway mako makoctl grim dbus-daemon",
        ));
    }
    probe(&fs::canonicalize(&args[0])?)
}
