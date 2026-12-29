//! P22 guest fixtures. The desktop drives the scenario, a short-lived helper
//! inspects peers, and the restricted UI verifies the login before presenting.
use super::{
    LIMIT, SW, wait_for,
    wayland_login::{Denied, Login, Placement, Request},
    wayland_peer,
};
use keyveil_daemon::streams::{receive_one, send_one};
use nix::sys::socket::{getsockopt, sockopt::PeerPidfd};
use rustix::{
    net::sockopt::socket_peercred,
    process::{Signal, pidfd_send_signal},
};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::{
        fd::AsFd,
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const RUNTIME: &str = "/run/user/1100";
const ENDPOINT: &str = "/run/p22-peer.sock";
const UID: u32 = 1100;
const POC_EXECUTABLE: &str = "/etc/keyveil/compositor";

fn discover() -> Result<UnixStream, &'static str> {
    wayland_peer::discover(Path::new(RUNTIME), UID, Path::new(POC_EXECUTABLE))
}

fn input() -> UnixStream {
    let stream = UnixStream::from(io::stdin().as_fd().try_clone_to_owned().unwrap());
    stream.set_read_timeout(Some(2 * LIMIT)).unwrap();
    stream
}

#[track_caller]
pub(super) fn expect(stream: &mut UnixStream, value: u8) {
    let mut byte = [0];
    stream.read_exact(&mut byte).unwrap();
    assert_eq!(byte, [value]);
}

pub(super) fn assert_unprivileged() {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    for name in ["CapEff", "CapPrm", "CapAmb", "CapBnd"] {
        let empty = format!("{name}:\t0000000000000000");
        assert!(status.lines().any(|l| l == empty));
    }
    assert!(status.lines().any(|l| l == "NoNewPrivs:\t1"));
}

pub(super) fn connector() {
    use rustix::process::{DumpableBehavior, set_dumpable_behavior};
    set_dumpable_behavior(DumpableBehavior::NotDumpable).unwrap();
    assert_unprivileged();
    assert_eq!(rustix::process::geteuid().as_raw(), UID);
    let broker = input();
    assert_eq!(socket_peercred(&broker).unwrap().uid.as_raw(), 1301);
    match discover() {
        Ok(display) => {
            send_one(&broker, display.as_fd()).unwrap();
            println!("P22_UNPRIVILEGED_PEER");
        }
        Err("socket-unavailable") => println!("P22_NO_CANDIDATE"),
        Err("ambiguous-display") => println!("P22_MULTIPLE_CANDIDATES"),
        Err("connect-failed") => println!("P22_STALE_SOCKET"),
        Err(_) => panic!("unexpected discovery failure"),
    }
}

fn receive() -> io::Result<UnixStream> {
    let endpoint = UnixStream::connect(ENDPOINT)?;
    let server = socket_peercred(&endpoint)?;
    assert!(server.uid.is_root() && server.pid.as_raw_nonzero().get() == 1);
    endpoint.set_read_timeout(Some(std::time::Duration::from_secs(4)))?;
    receive_one(&endpoint).map(UnixStream::from)
}

fn request(placement: Placement) -> Request {
    let login = Login::begin(UID).unwrap();
    login.bind(receive().unwrap(), placement).unwrap()
}

pub(super) fn check(mode: &str) {
    let placement = match mode {
        "session" => Placement::Session,
        "user-manager" => Placement::UserManager,
        _ => panic!("invalid placement"),
    };
    assert_unprivileged();
    assert_eq!(
        fs::read_dir(RUNTIME).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    let mut control = input();
    expect(&mut control, b'W');
    assert!(receive().is_err());
    control.write_all(b"W").unwrap();
    expect(&mut control, b'A');
    assert!(receive().is_err());
    control.write_all(b"A").unwrap();
    expect(&mut control, b'I');
    assert!(receive().is_err());
    control.write_all(b"I").unwrap();
    expect(&mut control, b'C');

    let other = match placement {
        Placement::Session => Placement::UserManager,
        Placement::UserManager => Placement::Session,
    };
    let login = Login::begin(UID).unwrap();
    let display = receive().unwrap();
    assert!(matches!(
        login.bind(display, other),
        Err(Denied::WrongPlacement)
    ));
    println!("P22_WRONG_PLACEMENT");
    let mut first = request(placement);
    match placement {
        Placement::Session => println!("P22_SESSION"),
        Placement::UserManager => println!("P22_USER_MANAGER"),
    }
    let frame = Command::new(env::current_exe().unwrap().with_file_name("presentation"))
        .arg("--child")
        .env("WAYLAND_SOCKET", "0")
        .stdin(Stdio::from(first.handoff().unwrap()))
        .stderr(Stdio::inherit())
        .output()
        .unwrap();
    assert!(frame.status.success());
    assert_eq!(frame.stdout, b"presented 0\ncommand 0\n");
    first.revalidate().unwrap();
    control.write_all(b"P").unwrap();
    expect(&mut control, b'L');
    assert!(matches!(
        first.revalidate(),
        Err(Denied::Notification | Denied::Session)
    ));
    control.write_all(b"L").unwrap();
    expect(&mut control, b'U');
    assert!(first.handoff().is_err());
    drop(first);
    let mut second = request(placement);
    control.write_all(b"U").unwrap();
    // Neither lock nor unlock overlaps a check. Only the queued notification
    // can distinguish this interval from continuous availability.
    expect(&mut control, b'S');
    assert_eq!(second.revalidate(), Err(Denied::Notification));
    assert!(second.handoff().is_err());
    drop(second);
    let mut interrupted = request(placement);
    interrupted.disconnect_bus();
    assert_eq!(interrupted.revalidate(), Err(Denied::Unavailable));
    let mut third = request(placement);
    assert!(interrupted.handoff().is_err());
    println!("P22_BUS_CLOSED");
    control.write_all(b"S").unwrap();
    wait_for("display logout", || third.revalidate().is_err());
    control.write_all(b"E").unwrap();
    expect(&mut control, b'N');
    assert!(third.handoff().is_err());
    request(placement).revalidate().unwrap();
    control.write_all(b"N").unwrap();
}

pub(super) fn desktop(previous: &str, executable: &Path) -> (String, PathBuf, UnixStream) {
    let mut ready = None;
    wait_for("new Wayland login", || {
        let Ok(display) = wayland_peer::discover(Path::new(RUNTIME), UID, executable) else {
            return false;
        };
        let output = Command::new(format!("{SW}/loginctl"))
            .args(["show-user", "fixture", "-p", "Display", "--value"])
            .output()
            .unwrap();
        let id = String::from_utf8(output.stdout).unwrap().trim().to_owned();
        if !output.status.success() || id.is_empty() || id == previous {
            return false;
        }
        let pid = socket_peercred(&display).unwrap().pid;
        let path = fs::read_dir(RUNTIME)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .as_encoded_bytes()
                    .strip_prefix(b"wayland-")
                    .is_some_and(|n| !n.is_empty() && n.iter().all(u8::is_ascii_digit))
                    && UnixStream::connect(path)
                        .is_ok_and(|s| socket_peercred(&s).unwrap().pid == pid)
            })
            .unwrap();
        ready = Some((id, path, display));
        true
    });
    ready.unwrap()
}

pub(super) fn driver() {
    let (id, path, display) = desktop("", Path::new(POC_EXECUTABLE));
    let original = socket_peercred(&display).unwrap().pid;
    let process = getsockopt(&display, PeerPidfd).unwrap();
    assert_eq!(
        UnixStream::connect(ENDPOINT).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    let mut control = UnixStream::connect("/run/p22-ui.sock").unwrap();
    control.set_read_timeout(Some(2 * LIMIT)).unwrap();
    println!("P22_LOGIN");
    let other = path.with_file_name("wayland-42");
    let alias = path.with_file_name("wayland-43");
    let hidden = path.with_file_name("original");
    fs::rename(&path, &hidden).unwrap();
    let competing = UnixListener::bind(&path).unwrap();
    assert_eq!(discover().unwrap_err(), "socket-unavailable");
    control.write_all(b"W").unwrap();
    expect(&mut control, b'W');
    println!("P22_OTHER_REJECTED");
    fs::rename(hidden, &other).unwrap();
    fs::hard_link(&other, &alias).unwrap();
    assert_eq!(discover().unwrap_err(), "ambiguous-display");
    control.write_all(b"A").unwrap();
    expect(&mut control, b'A');
    fs::remove_file(&alias).unwrap();
    println!("P22_AMBIGUOUS");
    let original_mode = fs::metadata(&path).unwrap().permissions();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    let blocked = discover();
    fs::set_permissions(&path, original_mode).unwrap();
    assert_eq!(blocked.unwrap_err(), "connect-failed");
    // Leave a socket without a listener for the on-demand connector to inspect.
    drop(UnixListener::bind(&alias).unwrap());
    assert_eq!(discover().unwrap_err(), "connect-failed");
    control.write_all(b"I").unwrap();
    expect(&mut control, b'I');
    fs::remove_file(alias).unwrap();
    assert_eq!(socket_peercred(discover().unwrap()).unwrap().pid, original);
    println!("P22_INCOMPLETE");
    control.write_all(b"C").unwrap();
    expect(&mut control, b'P');
    fs::rename(other, &path).unwrap();
    drop(competing);
    println!("P22_PRESENTED");

    let login = |action: &str| {
        assert!(
            Command::new(format!("{SW}/loginctl"))
                .args([action, &id])
                .status()
                .unwrap()
                .success()
        )
    };
    login("lock-session");
    control.write_all(b"L").unwrap();
    expect(&mut control, b'L');
    println!("P22_LOCKED");
    login("unlock-session");
    control.write_all(b"U").unwrap();
    expect(&mut control, b'U');
    login("lock-session");
    login("unlock-session");
    control.write_all(b"S").unwrap();
    expect(&mut control, b'S');
    println!("P22_SHORT_LOCK");

    // Stop only the compositor of this disposable login, without using its IPC.
    pidfd_send_signal(&process, Signal::TERM).unwrap();
    expect(&mut control, b'E');
    println!("P22_LOGOUT");
    let (_, _, new_display) = desktop(&id, Path::new(POC_EXECUTABLE));
    assert_ne!(socket_peercred(&new_display).unwrap().pid, original);
    control.write_all(b"N").unwrap();
    expect(&mut control, b'N');
    println!("P22_RELOGIN");
    println!("P22_DONE");
}
