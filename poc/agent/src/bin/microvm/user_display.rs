//! Exercise the installed display connector and brokers after a stock SDDM login.
use super::{
    LIMIT, Process, SW, WORK, wait_for,
    wayland::{assert_unprivileged, desktop, expect},
};
use keyveil_daemon::logind::DisplayTarget;
use nix::sys::socket::{getsockopt, sockopt::PeerPidfd};
use rustix::{
    net::sockopt::socket_peercred,
    process::{Signal, pidfd_send_signal},
};
use std::{
    env, fs,
    io::{self, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    path::Path,
    process::{Command, Stdio},
};

const CONNECTOR: &str = "/run/keyveil-sudo-input-display.sock";
const MOVED: &str = "/run/user/1100/wayland-42";

fn ai_sudo(session: &str, display: &Path) {
    fs::create_dir_all(WORK).unwrap();
    fs::create_dir_all("/home/fixture/.config/keyveil").unwrap();
    fs::write(
        "/home/fixture/.config/keyveil/config.toml",
        "[agent_sudo]\nuse_auth_cache = true\n",
    )
    .unwrap();
    let command = |name: &str| {
        let mut cmd = Command::new(format!("{SW}/{name}"));
        cmd.current_dir(WORK)
            .env("XDG_SESSION_ID", session)
            .env("WAYLAND_DISPLAY", display)
            .stdin(Stdio::null());
        cmd
    };
    let mut daemon = Process(command("keyveild").spawn().unwrap());
    wait_for("desktop daemon", || {
        assert!(daemon.0.try_wait().unwrap().is_none());
        command("keyveil")
            .arg("status")
            .output()
            .unwrap()
            .stdout
            .starts_with(b"Idle ")
    });
    let doctor = command("keyveil")
        .args(["doctor", "--json"])
        .output()
        .unwrap();
    let checks: serde_json::Value = serde_json::from_slice(&doctor.stdout).unwrap();
    assert_eq!(checks["compositor.config"], "unset");
    assert_eq!(checks["wayland.layer_shell"], "available");
    assert_eq!(checks["wayland.presentation"], "available");
    assert!(doctor.status.success());
    println!("USER_DISPLAY_NO_IPC");
    let output = command("keyveil")
        .args(["sudo", "--impact", "guest identity", "--"])
        .arg(env::var_os("KEYVEIL_VM_ID_PROGRAM").unwrap())
        .arg("-u")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "AI Sudo returned {}",
        output.status
    );
    assert_eq!(output.stdout, b"0\n");
}

fn diagnostic() -> std::process::Output {
    Command::new(format!("{SW}/keyveil-display-connect"))
        .arg("--check")
        .env("WAYLAND_DISPLAY", "wayland-999")
        .output()
        .unwrap()
}

pub(super) fn driver() {
    assert!(
        !Path::new("/etc/systemd/system/keyveil-display-controller.service")
            .try_exists()
            .unwrap()
    );
    println!("USER_DISPLAY_NO_OBSERVER");
    let profile: serde_json::Value =
        serde_json::from_slice(&fs::read("/etc/keyveil/compositor.json").unwrap()).unwrap();
    let executable = Path::new(profile["executable"].as_str().unwrap());
    let (session, path, display) = desktop("", executable);
    let original = socket_peercred(&display).unwrap();
    assert_eq!(original.uid.as_raw(), 1100);
    let process = getsockopt(&display, PeerPidfd).unwrap();
    for endpoint in [CONNECTOR, "/run/keyveil-sudo-display.sock"] {
        assert_eq!(
            UnixStream::connect(endpoint).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
    println!("USER_DISPLAY_READY");
    let preflight = diagnostic();
    assert!(preflight.status.success());
    assert_eq!(preflight.stdout, b"ok\n");
    println!("USER_DISPLAY_PREFLIGHT");

    let mut control = UnixStream::connect("/run/keyveil-sudo-input-1100.sock").unwrap();
    control.set_read_timeout(Some(2 * LIMIT)).unwrap();
    expect(&mut control, b'S');
    let mut rejected = |command: u8, reason: &[u8]| {
        let result = diagnostic();
        assert!(!result.status.success());
        assert_eq!(result.stdout, reason);
        control.write_all(&[command]).unwrap();
        expect(&mut control, command);
    };

    // The diagnostic and the protected broker must both reject these candidates.
    let saved = path.with_extension("original");
    fs::rename(&path, &saved).unwrap();
    let other = UnixListener::bind(&path).unwrap();
    rejected(b'W', b"socket-unavailable\n");
    println!("USER_DISPLAY_WRONG_PEER");
    let moved = Path::new(MOVED);
    let alias = moved.with_file_name("wayland-43");
    fs::rename(&saved, moved).unwrap();
    fs::hard_link(moved, &alias).unwrap();
    rejected(b'A', b"ambiguous-display\n");
    fs::remove_file(alias).unwrap();
    println!("USER_DISPLAY_AMBIGUOUS");
    // The connector runs as the desktop user, with no DAC override.
    let mode = fs::metadata(&path).unwrap().permissions();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    rejected(b'I', b"connect-failed\n");
    fs::set_permissions(&path, mode).unwrap();
    println!("USER_DISPLAY_INCOMPLETE");

    // Leave the other listener on the original name during real broker use.
    assert!(diagnostic().status.success());
    ai_sudo(&session, moved);
    println!("USER_DISPLAY_AI_SUDO");
    control.write_all(b"C").unwrap();
    expect(&mut control, b'P');
    fs::rename(moved, &path).unwrap();
    drop(other);
    println!("USER_DISPLAY_PRESENTED");
    let login = |action: &str| {
        assert!(
            Command::new(format!("{SW}/loginctl"))
                .args([action, &session])
                .status()
                .unwrap()
                .success()
        );
    };
    login("lock-session");
    expect(&mut control, b'R');
    println!("USER_DISPLAY_REVOKED");
    login("unlock-session");
    control.write_all(b"U").unwrap();
    expect(&mut control, b'N');
    assert_eq!(
        socket_peercred(UnixStream::connect(path).unwrap())
            .unwrap()
            .pid,
        original.pid
    );
    println!("USER_DISPLAY_RECONNECTED");
    login("lock-session");
    login("unlock-session");
    control.write_all(b"T").unwrap();
    expect(&mut control, b'T');
    println!("USER_DISPLAY_SHORT_LOCK");

    // Terminate only the original peer of the disposable guest's login.
    pidfd_send_signal(&process, Signal::TERM).unwrap();
    expect(&mut control, b'E');
    println!("USER_DISPLAY_LOGOUT");
    let (_, _, replacement) = desktop(&session, executable);
    assert_ne!(socket_peercred(&replacement).unwrap().pid, original.pid);
    assert!(diagnostic().status.success());
    control.write_all(b"L").unwrap();
    expect(&mut control, b'B');
    println!("USER_DISPLAY_RELOGIN");
    println!("USER_DISPLAY_DONE");
}

pub(super) fn check(endpoint: &str, selector: &str) {
    let other = match selector {
        "user/user-manager" => {
            eprintln!("USER_DISPLAY_USER_MANAGER");
            "user/session"
        }
        "user/session" => {
            eprintln!("USER_DISPLAY_SESSION");
            "user/user-manager"
        }
        _ => panic!("unexpected display placement"),
    };
    assert_eq!(endpoint, CONNECTOR);
    let mut control = UnixStream::from(io::stdin().as_fd().try_clone_to_owned().unwrap());
    control.set_read_timeout(Some(2 * LIMIT)).unwrap();
    assert_unprivileged();
    let target = DisplayTarget::parse(selector, endpoint).unwrap();
    let connect = || target.connect(1100);
    control.write_all(b"S").unwrap();
    for command in *b"WAI" {
        expect(&mut control, command);
        assert!(connect().is_err());
        control.write_all(&[command]).unwrap();
    }
    expect(&mut control, b'C');
    assert_eq!(
        UnixStream::connect(MOVED).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    let Err(error) = DisplayTarget::parse(other, endpoint).unwrap().connect(1100) else {
        panic!("wrong display placement was accepted");
    };
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(error.to_string(), "placement-mismatch");
    eprintln!("USER_DISPLAY_WRONG_PLACEMENT");
    let (_request, operation) = connect().unwrap();
    let (display, dialog) = connect().unwrap();
    assert!(operation.permits_dialog(&dialog));
    eprintln!("USER_DISPLAY_DIALOG");
    let frame = Command::new(env::current_exe().unwrap().with_file_name("presentation"))
        .arg("--child")
        .env("WAYLAND_SOCKET", "0")
        .stdin(Stdio::from(OwnedFd::from(display)))
        .stderr(Stdio::inherit())
        .output()
        .unwrap();
    assert!(frame.status.success());
    assert_eq!(frame.stdout, b"presented 0\ncommand 0\n");
    assert!(operation.permits_dialog(&dialog));
    control.write_all(b"P").unwrap();
    wait_for("logind lock", || !operation.active() && !dialog.active());
    control.write_all(b"R").unwrap();
    expect(&mut control, b'U');
    let (_display, next) = connect().unwrap();
    assert!(next.revalidate());
    assert!(!operation.permits_dialog(&next));
    assert!(!dialog.revalidate());
    control.write_all(b"N").unwrap();
    expect(&mut control, b'T');
    assert!(!next.revalidate());
    let (_display, before_logout) = connect().unwrap();
    assert!(before_logout.revalidate());
    control.write_all(b"T").unwrap();
    wait_for("logind session termination", || !before_logout.active());
    control.write_all(b"E").unwrap();
    expect(&mut control, b'L');
    let (_display, current) = connect().unwrap();
    assert!(current.revalidate());
    assert!(!before_logout.revalidate());
    control.write_all(b"B").unwrap();
}
