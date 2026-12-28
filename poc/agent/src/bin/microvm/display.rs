//! Only the disposable guest's Sway service launches this driver.
use super::{LIMIT, SW, wait_for};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::{UnixListener, UnixStream},
    },
    path::Path,
    process::{Command, Stdio},
};

const RUNTIME: &str = "/run/user/1100";
const OTHER: &str = "/run/user/1100/other";

fn allow(path: &Path, access: &str) {
    assert!(
        Command::new("setfacl")
            .args(["-m", &format!("u:kv-ui:{access}")])
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}

pub(super) fn driver() {
    println!("P18_DRIVER");
    let directory = Path::new(RUNTIME);
    let display = directory.join(env::var_os("WAYLAND_DISPLAY").unwrap());
    allow(directory, "--x");
    allow(&display, "rw-");
    std::os::unix::fs::symlink(&display, directory.join("selected")).unwrap();
    let _other = UnixListener::bind(OTHER).unwrap();
    allow(Path::new(OTHER), "rw-");
    let mut service = UnixStream::connect("/run/p18.sock").unwrap();
    service.set_read_timeout(Some(LIMIT)).unwrap();
    let mut byte = [0];
    service.read_exact(&mut byte).unwrap();
    assert_eq!(byte, *b"P");
    assert!(
        Command::new(format!("{SW}/loginctl"))
            .args(["lock-session", &env::var("XDG_SESSION_ID").unwrap()])
            .status()
            .unwrap()
            .success()
    );
    service.read_exact(&mut byte).unwrap();
    assert_eq!(byte, *b"R");
    println!("P18_DONE");
    let _ = Command::new("swaymsg").arg("exit").status();
}

pub(super) fn check() {
    use keyveil_daemon::logind::DisplaySession;
    println!("P18_SERVICE");
    let mut control = UnixStream::from(io::stdin().as_fd().try_clone_to_owned().unwrap());
    let status = fs::read_to_string("/proc/self/status").unwrap();
    assert!(status.lines().any(|line| line == "NoNewPrivs:\t1"));
    assert!(
        status
            .lines()
            .any(|line| line == "CapEff:\t0000000000000000")
    );
    let verify = |stream: &UnixStream| DisplaySession::verify(stream, 1100, "p18-sway.service");
    let other = UnixStream::connect(OTHER).unwrap();
    assert!(verify(&other).is_err());
    println!("P18_WRONG_PEER");
    let display = UnixStream::connect(Path::new(RUNTIME).join("selected")).unwrap();
    let session = verify(&display).unwrap();
    println!("P18_CONNECTED");
    let probe = env::current_exe().unwrap().with_file_name("presentation");
    let frame = Command::new(probe)
        .arg("--child")
        .env("WAYLAND_SOCKET", "0")
        .stdin(Stdio::from(OwnedFd::from(display)))
        .stderr(Stdio::inherit())
        .output()
        .unwrap();
    assert!(frame.status.success());
    assert_eq!(frame.stdout, b"presented 0\ncommand 0\n");
    assert!(session.active());
    println!("P18_PRESENTED");
    control.write_all(b"P").unwrap();
    wait_for("logind lock", || !session.active());
    println!("P18_REVOKED");
    control.write_all(b"R").unwrap();
}
