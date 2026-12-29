//! Run only in an offline, disposable Debian VM with greetd, Sway, wtype and
//! the AppImage under /root. Boot with keyveil.disposable=user-display and
//! optionally keyveil.placement=user-manager for a systemd --user scope.
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::{
        fs::{MetadataExt, PermissionsExt, chown},
        net::{UnixListener, UnixStream},
    },
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const PROFILE: &str = "/etc/keyveil/compositor.json";
const CONTROL: &str = "/run/keyveil-session-fixture.sock";
const CLI: &str = "/opt/keyveil/bin/keyveil";
const CHECK: &str = "/opt/keyveil/bin/keyveil-display-connect";
const WAIT: Duration = Duration::from_secs(35);

fn wait(label: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < WAIT, "timeout waiting for {label}");
        thread::sleep(Duration::from_millis(100));
    }
}

fn services(args: &[&str], success: bool) {
    let out = Command::new("/root/Keyveil.AppImage")
        .env("APPIMAGE_EXTRACT_AND_RUN", "1")
        .arg("services")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{args:?}: {out:?}");
}

fn pipe_input(command: &mut Command, input: &[u8]) {
    let mut child = command.stdin(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    assert!(child.wait().unwrap().success());
}

fn expect(stream: &mut UnixStream, expected: &str) {
    let mut event = vec![0; expected.len()];
    stream.read_exact(&mut event).unwrap();
    assert_eq!(event, expected.as_bytes());
    println!("DISPLAY_GUEST_{expected}");
}

fn install(placement: &str) {
    assert!(!Path::new("/opt/keyveil").exists());
    let pam = fs::read("/etc/pam.d/sudo").unwrap();
    let config = "/root/keyveil.json";
    let input = r#"{"uid":1000,"sudo":true,"ai_sudo":true,
        "user_compositor":{"executable":"/usr/bin/sway","placement":"PLACEMENT"}}"#
        .replace("PLACEMENT", placement);
    fs::write(config, input.replace("/usr/bin/sway", "/missing/desktop")).unwrap();
    services(&["install", config], false);
    assert!(!Path::new("/opt/keyveil").exists());
    fs::write(config, input).unwrap();
    services(&["install", config], true);
    assert_eq!(fs::read("/etc/pam.d/sudo").unwrap(), pam);
    for file in [CHECK, PROFILE] {
        let meta = fs::metadata(file).unwrap();
        assert_eq!((meta.uid(), meta.mode() & 0o022), (0, 0));
    }
    println!("DISPLAY_GUEST_INSTALLED");
}

fn prepare_user() -> [u8; 12] {
    assert_eq!(fs::metadata("/proc/self").unwrap().uid(), 0);
    assert!(
        fs::read_dir("/sys/class/net")
            .unwrap()
            .all(|net| net.unwrap().file_name() == "lo")
    );
    assert!(
        fs::read_to_string("/etc/os-release")
            .unwrap()
            .lines()
            .any(|line| line == "ID=debian")
    );
    assert!(
        Command::new("useradd")
            .args(["-m", "-u", "1000", "-U", "fixture"])
            .status()
            .unwrap()
            .success()
    );
    // A fresh test-only password is passed through pipes in this guest.
    let mut code = [0; 12];
    fs::File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut code)
        .unwrap();
    for digit in &mut code {
        *digit = b'0' + *digit % 10;
    }
    pipe_input(
        &mut Command::new("chpasswd"),
        &[b"fixture:".as_slice(), &code, b"\n"].concat(),
    );
    let mut sudoers = fs::File::create_new("/etc/sudoers.d/keyveil-test").unwrap();
    sudoers
        .set_permissions(fs::Permissions::from_mode(0o440))
        .unwrap();
    writeln!(sudoers, "Defaults:fixture timestamp_timeout=0,passwd_tries=1\nfixture ALL=(root) PASSWD: /usr/bin/id -u").unwrap();
    code
}

fn login(launcher: &str) -> UnixStream {
    let listener = UnixListener::bind(CONTROL).unwrap();
    chown(CONTROL, None, Some(1000)).unwrap();
    fs::set_permissions(CONTROL, fs::Permissions::from_mode(0o660)).unwrap();
    fs::write(
        "/etc/greetd/config.toml",
        format!(
            r#"
[terminal]
vt = 1
[initial_session]
command = "{launcher}env WLR_RENDERER=pixman /usr/bin/sway -c /run/keyveil-sway.conf"
user = "fixture"
[default_session]
command = "/usr/bin/sleep infinity"
user = "fixture"
"#
        ),
    )
    .unwrap();
    let exe = env::current_exe().unwrap();
    fs::write("/run/keyveil-sway.conf", format!(
        "xwayland disable\nexec systemd-cat -t keyveil-desktop-test {} --ignored --exact appimage_authenticates_in_a_user_session --nocapture\n",
        exe.display(),
    )).unwrap();
    assert!(
        Command::new("systemctl")
            .args(["start", "greetd"])
            .status()
            .unwrap()
            .success()
    );
    listener.set_nonblocking(true).unwrap();
    let mut client = None;
    wait("Sway session", || {
        client = listener.accept().ok();
        client.is_some()
    });
    let (control, _) = client.unwrap();
    control.set_read_timeout(Some(WAIT)).unwrap();
    control
}

fn run_guest(user_manager: bool) {
    let code = prepare_user();
    let (placement, other, launcher) = if user_manager {
        (
            "user-manager",
            "session",
            "systemd-run --user --scope --quiet -- ",
        )
    } else {
        ("session", "user-manager", "")
    };
    install(placement);
    let mut control = login(launcher);
    control.write_all(&code).unwrap();
    for event in ["READY", "CANCELLED", "SUDO", "AI_CANCELLED", "AI_SUDO"] {
        expect(&mut control, event);
    }
    let saved = fs::read_to_string(PROFILE).unwrap();
    fs::write(PROFILE, saved.replace(placement, other)).unwrap();
    control.write_all(b"OTHER_PLACEMENT").unwrap();
    expect(&mut control, "PLACEMENT_REJECTED");
    fs::write(PROFILE, saved.replace("/usr/bin/sway", "/usr/bin/true")).unwrap();
    control.write_all(b"OTHER_EXECUTABLE").unwrap();
    expect(&mut control, "EXECUTABLE_REJECTED");
    services(&["uninstall"], false);
    assert!(Path::new(CHECK).is_file());
    fs::write(PROFILE, saved).unwrap();
    services(&["uninstall"], true);
    for path in [
        CHECK,
        PROFILE,
        "/run/keyveil-sudo-input-display.sock",
        "/run/keyveil-sudo-display.sock",
        "/run/keyveil-ai-sudo-source.sock",
        "/etc/systemd/system/keyveil-sudo-display@.service",
        "/etc/systemd/system/sockets.target.wants/keyveil-sudo-input-display.socket",
    ] {
        assert_eq!(
            fs::symlink_metadata(path).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }
    println!("DISPLAY_GUEST_REMOVED");
}

fn status(expected: &str) -> bool {
    let out = Command::new(CLI)
        .args(["status", "--json"])
        .output()
        .unwrap();
    out.status.success() && String::from_utf8_lossy(&out.stdout).contains(expected)
}

fn user_systemctl(args: &[&str]) {
    let result = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .status()
        .unwrap();
    assert!(result.success(), "systemctl --user {args:?} failed");
}

fn start_daemon() {
    fs::create_dir_all(".config/keyveil").unwrap();
    fs::write(
        ".config/keyveil/config.toml",
        "[agent_sudo]\nauth_mode = \"password\"\nuse_auth_cache = false\n",
    )
    .unwrap();
    let unit = Command::new(CLI)
        .args(["export", "systemd"])
        .output()
        .unwrap();
    assert!(unit.status.success());
    fs::create_dir_all(".config/systemd/user").unwrap();
    fs::write(".config/systemd/user/keyveild.service", unit.stdout).unwrap();
    user_systemctl(&[
        "import-environment",
        "XDG_SESSION_ID",
        "WAYLAND_DISPLAY",
        "SWAYSOCK",
    ]);
    user_systemctl(&["daemon-reload"]);
    user_systemctl(&["enable", "--now", "keyveild.service"]);
    wait("desktop daemon", || status("idle"));
}

fn sudo(ai: bool, password: Option<&[u8]>) {
    let mut cmd = if ai {
        let mut cmd = Command::new(CLI);
        cmd.args(["sudo", "--impact", "guest identity", "--"]);
        cmd
    } else {
        let mut cmd = Command::new("/usr/bin/sudo");
        cmd.env("SUDO_ASKPASS", "/opt/keyveil/bin/keyveil-sudo-askpass")
            .args(["-k", "-A", "--"]);
        cmd
    };
    let mut child = cmd
        .args(["/usr/bin/id", "-u"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    wait("credential UI", || {
        assert!(
            child.try_wait().unwrap().is_none(),
            "operation ended before input"
        );
        if ai {
            status("AgentSudo")
                && fs::read_dir("/proc").unwrap().flatten().any(|e| {
                    fs::read_to_string(e.path().join("comm"))
                        .is_ok_and(|s| s.trim() == "keyveil-ai-askp")
                })
        } else {
            status("Interaction")
        }
    });
    thread::sleep(Duration::from_millis(650));
    assert!(Command::new(CLI).arg("focus").status().unwrap().success());
    thread::sleep(Duration::from_millis(750));
    let key = if let Some(code) = password {
        pipe_input(Command::new("wtype").args(["-d", "42", "-"]), code);
        "Return"
    } else {
        "Escape"
    };
    assert!(
        Command::new("wtype")
            .args(["-k", key])
            .status()
            .unwrap()
            .success()
    );
    wait("sudo response", || child.try_wait().unwrap().is_some());
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.success(), password.is_some());
    assert_eq!(
        out.stdout,
        if password.is_some() {
            b"0\n".as_slice()
        } else {
            b""
        }
    );
    wait("idle", || status("idle"));
}

fn run_desktop() {
    assert_eq!(fs::metadata("/proc/self").unwrap().uid(), 1000);
    env::set_current_dir("/home/fixture").unwrap();
    let mut control = UnixStream::connect(CONTROL).unwrap();
    control.set_read_timeout(Some(WAIT)).unwrap();
    assert!(
        Command::new("loginctl")
            .args([
                "show-session",
                &env::var("XDG_SESSION_ID").unwrap(),
                "-p",
                "Type",
                "-p",
                "Class",
                "-p",
                "Active",
                "-p",
                "Seat"
            ])
            .status()
            .unwrap()
            .success()
    );
    let mut code = [0; 12];
    control.read_exact(&mut code).unwrap();
    for role in ["sudo", "sudo-input"] {
        assert_eq!(
            UnixStream::connect(format!("/run/keyveil-{role}-display.sock"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
    }
    let check = || {
        Command::new(CHECK)
            .arg("--check")
            .env("WAYLAND_DISPLAY", "wayland-999")
            .output()
            .unwrap()
    };
    let diagnostic = check();
    assert!(diagnostic.status.success(), "{diagnostic:?}");
    assert_eq!(diagnostic.stdout, b"ok\n");
    start_daemon();
    control.write_all(b"READY").unwrap();
    sudo(false, None);
    control.write_all(b"CANCELLED").unwrap();
    sudo(false, Some(&code));
    control.write_all(b"SUDO").unwrap();
    sudo(true, None);
    control.write_all(b"AI_CANCELLED").unwrap();
    sudo(true, Some(&code));
    control.write_all(b"AI_SUDO").unwrap();
    expect(&mut control, "OTHER_PLACEMENT");
    let diagnostic = check();
    assert!(!diagnostic.status.success());
    assert_eq!(diagnostic.stdout, b"placement-mismatch\n");
    control.write_all(b"PLACEMENT_REJECTED").unwrap();
    expect(&mut control, "OTHER_EXECUTABLE");
    let diagnostic = check();
    assert!(!diagnostic.status.success());
    assert_eq!(diagnostic.stdout, b"socket-unavailable\n");
    let denied = Command::new("/usr/bin/sudo")
        .env("SUDO_ASKPASS", "/opt/keyveil/bin/keyveil-sudo-askpass")
        .args(["-k", "-A", "--", "/usr/bin/id", "-u"])
        .output()
        .unwrap();
    assert!(!denied.status.success() && denied.stdout.is_empty());
    user_systemctl(&["disable", "--now", "keyveild.service"]);
    control.write_all(b"EXECUTABLE_REJECTED").unwrap();
}

#[test]
#[ignore = "installs services and authenticates only in a dedicated offline Debian VM"]
fn appimage_authenticates_in_a_user_session() {
    let cmdline = fs::read_to_string("/proc/cmdline").unwrap();
    assert!(
        cmdline
            .split_ascii_whitespace()
            .any(|v| v == "keyveil.disposable=user-display")
    );
    assert!(
        Command::new("systemd-detect-virt")
            .arg("--vm")
            .status()
            .unwrap()
            .success()
    );
    if env::var_os("SWAYSOCK").is_some() {
        run_desktop();
    } else {
        run_guest(
            cmdline
                .split_ascii_whitespace()
                .any(|v| v == "keyveil.placement=user-manager"),
        );
    }
}
