use super::*;
use std::{
    fs::{self, DirBuilder},
    os::unix::{
        fs::{DirBuilderExt, PermissionsExt, symlink},
        net::UnixListener,
    },
    path::PathBuf,
};

#[test]
fn only_the_connectors_own_non_root_uid_can_be_selected() {
    let uid = rustix::process::geteuid().as_raw();
    if uid != 0 {
        assert_eq!(parse(&[uid.to_string().into()]), Ok(uid));
        assert_eq!(parse(&["--check".into()]), Ok(uid));
    } else {
        assert_eq!(parse(&["--check".into()]), Err(CONFIG));
    }
    let other = if uid == 1100 { 1101 } else { 1100 };
    assert_eq!(parse(&[other.to_string().into()]), Err(CONFIG));
    for bad in [
        "0",
        "+1100",
        "001100",
        "4294967295",
        "example.service",
        "/run/user/1100/wayland-1",
    ] {
        assert_eq!(parse(&[bad.into()]), Err(CONFIG));
    }
    assert!(parse(&["1100".into(), "/tmp/socket".into()]).is_err());
}

struct Runtime(PathBuf);

impl Runtime {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "kv-socket-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        DirBuilder::new().mode(0o700).create(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn pinned_connection_accepts_only_owned_sockets_and_no_symlinks() {
    let runtime = Runtime::new();
    let uid = rustix::process::geteuid().as_raw();
    let path = runtime.0.join("wayland-1");
    let listener = UnixListener::bind(&path).unwrap();
    listener.set_nonblocking(true).unwrap();
    let directory = open_directory(&runtime.0, uid).unwrap();
    let pinned = pin_socket(&directory, c"wayland-1", uid).unwrap().unwrap();
    let stream = connect_pinned(&directory, c"wayland-1", uid, pinned).unwrap();
    let _server = listener.accept().unwrap();
    assert!(
        rustix::fs::fcntl_getfl(&stream)
            .unwrap()
            .contains(rustix::fs::OFlags::NONBLOCK)
    );
    assert!(open_directory(&runtime.0, uid + 1).is_err());
    assert!(
        pin_socket(&directory, c"wayland-1", uid + 1)
            .unwrap()
            .is_none()
    );
    let link = runtime.0.join("wayland-2");
    symlink(&path, &link).unwrap();
    assert!(pin_socket(&directory, c"wayland-2", uid).unwrap().is_none());
    let dir = runtime.0.join("link");
    symlink(&runtime.0, &dir).unwrap();
    assert!(open_directory(&dir, uid).is_err());
    let regular = runtime.0.join("wayland-3");
    fs::write(&regular, []).unwrap();
    assert!(pin_socket(&directory, c"wayland-3", uid).unwrap().is_none());
    assert!(listener.accept().is_err());
}

#[test]
fn replacing_a_pinned_socket_never_reaches_the_new_listener() {
    let runtime = Runtime::new();
    let uid = rustix::process::geteuid().as_raw();
    let path = runtime.0.join("wayland-1");
    let _original = UnixListener::bind(&path).unwrap();
    let directory = open_directory(&runtime.0, uid).unwrap();
    let pinned = pin_socket(&directory, c"wayland-1", uid).unwrap().unwrap();
    fs::rename(&path, runtime.0.join("old")).unwrap();
    let replacement = UnixListener::bind(&path).unwrap();
    replacement.set_nonblocking(true).unwrap();
    assert!(connect_pinned(&directory, c"wayland-1", uid, pinned).is_err());
    assert!(replacement.accept().is_err());
}

fn local_policy() -> Policy {
    Policy {
        uid: rustix::process::geteuid().as_raw(),
        executable: File::open("/proc/self/exe").unwrap(),
    }
}

#[test]
fn a_root_managed_profile_pins_the_administrators_executable() {
    let profile = Profile::read(
        br#"{"executable":"/bin/sh","placement":"session","trust":"root-managed"}"#.as_slice(),
    )
    .unwrap();
    assert_eq!(profile.placement, "session");
    assert_eq!(
        identity(&profile.executable.metadata().unwrap()),
        identity(&fs::metadata("/bin/sh").unwrap()),
    );
}

#[test]
fn an_invalid_profile_cannot_fall_back_to_root_managed() {
    for input in [
        r#"{"executable":"/bin/sh","placement":"session"}"#,
        r#"{"executable":"/bin/sh","placement":"session","trust":"unknown"}"#,
        r#"{"executable":"/bin/sh","placement":"other","trust":"root-managed"}"#,
        r#"{"executable":"/bin/sh","placement":"session","trust":{"read-only-under":"/"}}"#,
        r#"{"executable":"/bin/sh","placement":"session","trust":{"read-only-under":"bin"}}"#,
        r#"{"executable":"/bin/sh","placement":"session","trust":"root-managed","directory":"/opt"}"#,
    ] {
        assert_eq!(Profile::read(input.as_bytes()).err(), Some(CONFIG));
    }
}

#[test]
fn every_profile_requires_a_root_managed_executable() {
    let runtime = Runtime::new();
    let shared = runtime.0.join("shared");
    fs::create_dir(&shared).unwrap();
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
    let link = shared.join("compositor");
    symlink("/bin/sh", &link).unwrap();
    for executable in [
        link.as_path(),
        Path::new("/etc/os-release"),
        Path::new("bin/sh"),
    ] {
        for trust in [
            serde_json::json!("root-managed"),
            serde_json::json!({"read-only-under": "/bin"}),
        ] {
            let input = serde_json::json!({
                "executable": executable, "placement": "session", "trust": trust,
            });
            assert_eq!(
                Profile::read(input.to_string().as_bytes()).err(),
                Some("untrusted-executable"),
            );
        }
    }
}

#[test]
fn a_read_only_profile_checks_the_resolved_file_and_its_write_bits() {
    let actual = fs::canonicalize("/bin/sh").unwrap();
    let load = |directory: &Path| {
        let input = serde_json::json!({
            "executable": "/bin/sh", "placement": "user-manager",
            "trust": { "read-only-under": directory },
        });
        Profile::read(input.to_string().as_bytes())
    };
    assert_eq!(
        load(actual.parent().unwrap()).is_ok(),
        fs::metadata(&actual).unwrap().permissions().readonly(),
    );
    assert_eq!(
        load(Path::new("/other")).err(),
        Some("untrusted-executable")
    );
}

#[test]
#[ignore = "uses bubblewrap to install a temporary root-owned compositor and profile"]
fn a_distribution_profile_selects_the_same_peer_outside_the_store() {
    use std::process::Command;
    const PEER: &str = "/usr/bin/fixture-compositor";
    let runtime = Runtime::new();
    let binary = std::env::current_exe().unwrap();
    if binary == Path::new(PEER) {
        let profile = Profile::load().unwrap();
        let policy = Policy {
            uid: rustix::process::geteuid().as_raw(),
            executable: profile.executable,
        };
        let _listener = UnixListener::bind(runtime.0.join("wayland-1")).unwrap();
        policy.discover(&runtime.0).unwrap();
        return;
    }

    // Only the test UID maps to root, inside a fresh mount namespace.
    let peer = runtime.0.join("peer");
    let config = runtime.0.join("profile");
    fs::copy(binary, &peer).unwrap();
    for (mode, trust) in [
        (0o755, serde_json::json!("root-managed")),
        (0o555, serde_json::json!({"read-only-under": "/usr/bin"})),
    ] {
        fs::set_permissions(&peer, fs::Permissions::from_mode(mode)).unwrap();
        let profile = serde_json::json!({
            "executable": PEER, "placement": "session", "trust": trust,
        });
        fs::write(&config, profile.to_string()).unwrap();
        let mut guest = Command::new("bwrap");
        guest.args([
            "--unshare-all",
            "--die-with-parent",
            "--clearenv",
            "--uid",
            "0",
            "--gid",
            "0",
        ]);
        for path in ["/lib", "/lib64", "/usr/lib", "/usr/lib64", "/nix/store"] {
            guest.args(["--ro-bind-try", path, path]);
        }
        let result = guest
            .args([
                "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--chdir", "/tmp",
            ])
            .arg("--ro-bind")
            .arg(&config)
            .arg("/etc/keyveil/compositor.json")
            .arg("--ro-bind")
            .arg(&peer)
            .arg(PEER)
            .args([
                "--",
                PEER,
                "--ignored",
                "--exact",
                std::thread::current().name().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
    }
}

#[test]
fn the_peer_must_match_the_uid_and_executable_and_stay_connected() {
    let (stream, other) = UnixStream::pair().unwrap();
    let mut policy = local_policy();
    assert!(policy.matches_peer(&stream).unwrap());
    policy.uid += 1;
    assert!(!policy.matches_peer(&stream).unwrap());
    policy.uid -= 1;
    policy.executable = File::open("/bin/sh").unwrap();
    assert!(!policy.matches_peer(&stream).unwrap());
    drop(other);
    assert_eq!(policy.matches_peer(&stream), Err("peer-disconnected"));
}

#[test]
fn a_changed_executable_pin_rejects_the_still_running_compositor() {
    let runtime = Runtime::new();
    let _listener = UnixListener::bind(runtime.0.join("wayland-1")).unwrap();
    let mut policy = local_policy();
    assert!(policy.discover(&runtime.0).is_ok());
    // The OS now selects a different binary, but the old session is still live.
    policy.executable = File::open("/bin/sh").unwrap();
    assert_eq!(
        policy.discover(&runtime.0).unwrap_err(),
        "socket-unavailable"
    );
}

#[test]
fn discovery_requires_one_numbered_socket_of_the_pinned_binary() {
    let runtime = Runtime::new();
    let policy = local_policy();
    let discover = || policy.discover(&runtime.0);
    let path = runtime.0.join("wayland-42");
    let _other = UnixListener::bind(runtime.0.join("wayland-test")).unwrap();
    let _lock = UnixListener::bind(runtime.0.join("wayland-42.lock")).unwrap();
    assert!(discover().is_err());
    let _real = UnixListener::bind(&path).unwrap();
    symlink(&path, runtime.0.join("wayland-1")).unwrap();
    let display = discover().unwrap();
    assert!(
        !rustix::fs::fcntl_getfl(&display)
            .unwrap()
            .contains(rustix::fs::OFlags::NONBLOCK)
    );
    let _second = UnixListener::bind(runtime.0.join("wayland-99")).unwrap();
    assert_eq!(discover().unwrap_err(), "ambiguous-display");
}

#[test]
fn a_busy_candidate_prevents_handoff_even_with_a_verified_display() {
    let runtime = Runtime::new();
    let _ready = UnixListener::bind(runtime.0.join("wayland-1")).unwrap();
    let second = runtime.0.join("wayland-2");
    let busy = UnixListener::bind(&second).unwrap();
    // Linux accepts one queued connection even with a zero backlog.
    rustix::net::listen(&busy, 0).unwrap();
    let _queued = UnixStream::connect(&second).unwrap();
    let (socket, mut broker) = UnixStream::pair().unwrap();
    broker.set_nonblocking(true).unwrap();
    broker.write_all(b"?").unwrap();
    let policy = local_policy();
    assert_eq!(policy.serve(&runtime.0, &socket), Err("connect-failed"));
    assert_eq!(
        broker.read(&mut [0]).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );

    // Once the queue drains, both sockets can be identified.
    busy.accept().unwrap();
    assert_eq!(
        policy.discover(&runtime.0).unwrap_err(),
        "ambiguous-display"
    );
}

#[test]
fn an_alias_cannot_be_ignored_when_the_first_probe_fills_the_queue() {
    let runtime = Runtime::new();
    let path = runtime.0.join("wayland-42");
    let listener = UnixListener::bind(&path).unwrap();
    fs::hard_link(&path, runtime.0.join("wayland-43")).unwrap();
    rustix::net::listen(&listener, 0).unwrap();
    assert_eq!(
        local_policy().discover(&runtime.0).unwrap_err(),
        "connect-failed"
    );
}

#[test]
fn an_incomplete_scan_must_not_authorize_a_matching_socket() {
    let runtime = Runtime::new();
    let _real = UnixListener::bind(runtime.0.join("wayland-42")).unwrap();
    for number in 0..32 {
        fs::write(runtime.0.join(format!("wayland-{number}")), []).unwrap();
    }
    assert_eq!(
        local_policy().discover(&runtime.0).unwrap_err(),
        "discovery-limit"
    );
}

#[test]
fn discovery_starts_only_after_the_broker_has_subscribed() {
    let runtime = Runtime::new();
    let path = runtime.0.join("wayland-1");
    let listener = UnixListener::bind(&path).unwrap();
    listener.set_nonblocking(true).unwrap();
    let policy = local_policy();
    let (socket, mut broker) = UnixStream::pair().unwrap();
    socket.set_nonblocking(true).unwrap();
    broker.set_nonblocking(true).unwrap();
    // No connection may be attempted before the broker finishes subscribing.
    assert_eq!(policy.serve(&runtime.0, &socket), Err("broker"));
    broker.write_all(b"!").unwrap();
    assert_eq!(policy.serve(&runtime.0, &socket), Err("broker"));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[test]
fn broker_receives_only_a_verified_stream_and_cannot_choose_the_endpoint() {
    let runtime = Runtime::new();
    let listener = UnixListener::bind(runtime.0.join("wayland-1")).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut policy = local_policy();
    let (socket, mut broker) = UnixStream::pair().unwrap();
    broker.set_nonblocking(true).unwrap();
    broker.write_all(b"?").unwrap();
    policy.serve(&runtime.0, &socket).unwrap();
    let mut data = [0; 7];
    let mut received = UnixStream::from(keyveil_daemon::streams::receive_one(&broker).unwrap());
    let (mut server, _) = listener.accept().unwrap();
    server.write_all(b"display").unwrap();
    received.read_exact(&mut data).unwrap();
    assert_eq!(&data, b"display");

    policy.executable = File::open("/bin/sh").unwrap();
    broker.write_all(b"?").unwrap();
    assert!(policy.serve(&runtime.0, &socket).is_err());
    assert_eq!(
        broker.read(&mut data).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[test]
fn refusals_are_silent_except_for_a_fixed_diagnostic_in_check_mode() {
    let mut args =
        ["1000", "example.service", "/private/value", "/other/value"].map(OsString::from);
    let mut output = Vec::new();
    assert_eq!(dispatch(&args, &mut output), ExitCode::FAILURE);
    assert!(output.is_empty());
    args[0] = "--check".into();
    assert_eq!(dispatch(&args, &mut output), ExitCode::FAILURE);
    assert_eq!(&output, b"invalid-configuration\n");
}
