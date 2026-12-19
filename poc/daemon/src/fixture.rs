//! Private logind fixture. No host lock or session is modified.
use std::{
    env, fs,
    io::{self, BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
};
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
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
pub struct Session {
    address: String,
    connection: zbus::blocking::Connection,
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
            connection,
            _bus: bus,
        })
    }
}
pub fn loginctl() -> io::Result<()> {
    assert!(
        env::args().skip(1).collect::<Vec<_>>()
            == [
                "show-session",
                "fixture",
                "--property=LockedHint",
                "--property=Active",
            ],
    );
    println!("LockedHint=no\nActive=yes");
    Ok(())
}
impl Session {
    pub fn configure(&self, command: &mut Command, root: &Path) {
        command
            .env("XDG_SESSION_ID", "fixture")
            .env("DBUS_SYSTEM_BUS_ADDRESS", &self.address)
            .env("PATH", root.join("bin"));
    }
    pub fn prepare_for_sleep(&self, sleeping: bool) -> zbus::Result<()> {
        self.connection.emit_signal(
            None::<&str>,
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
            "PrepareForSleep",
            &(sleeping,),
        )
    }
    pub fn lock(&self) -> zbus::Result<()> {
        self.connection.emit_signal(
            None::<&str>,
            "/org/freedesktop/login1/session/fixture",
            "org.freedesktop.login1.Session",
            "Lock",
            &(),
        )
    }
}
