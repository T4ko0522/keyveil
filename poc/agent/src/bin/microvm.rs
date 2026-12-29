//! Guest entry points for the disposable microvm.nix machine.
#[path = "microvm/cases.rs"]
mod cases;
#[path = "microvm/display.rs"]
mod display;
#[path = "microvm/nh.rs"]
mod nh;
#[path = "microvm/password.rs"]
mod password;
#[path = "microvm/polkit.rs"]
mod polkit;
#[path = "microvm/samples.rs"]
mod samples;
#[path = "microvm/secrets/mod.rs"]
mod secrets;
#[path = "microvm/session.rs"]
mod session;
#[path = "microvm/status.rs"]
mod snapshot;
#[path = "microvm/user_display.rs"]
mod user_display;
#[path = "../../../virtual_pointer.rs"]
mod virtual_pointer;
#[path = "microvm/wayland.rs"]
mod wayland;
#[path = "microvm/wayland_login.rs"]
mod wayland_login;
#[path = "microvm/wayland_peer.rs"]
mod wayland_peer;
#[cfg(test)]
use session::allowed;
use session::{LIMIT, OBSERVE, Process, SW, Session, WORK, guest_uid, wait_for};
use snapshot::{socket, status};
use std::{
    env, fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::ExitCode,
    thread,
    time::{Duration, Instant},
};

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn main() -> ExitCode {
    let Some(euid) = guest_uid() else {
        return ExitCode::FAILURE;
    };
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [mode] if mode == "wayland-driver" && euid == "1100" => {
            wayland::driver();
            ExitCode::SUCCESS
        }
        [mode] if mode == "wayland-connect" && euid == "1100" => {
            wayland::connector();
            ExitCode::SUCCESS
        }
        [mode, placement] if mode == "wayland-check" && euid == "1301" => {
            wayland::check(placement);
            ExitCode::SUCCESS
        }
        [mode] if mode == "user-display-driver" && euid == "1100" => {
            user_display::driver();
            ExitCode::SUCCESS
        }
        [mode, uid, selector, endpoint] if mode == "sudo" && uid == "1100" && euid == "1301" => {
            user_display::check(endpoint, selector);
            ExitCode::SUCCESS
        }
        [mode] if mode == "display-driver" && euid == "1100" => {
            display::driver();
            ExitCode::SUCCESS
        }
        [mode] if mode == "display-check" && euid == "1301" => {
            display::check();
            ExitCode::SUCCESS
        }
        [mode] if mode == "local" && euid == "1100" => local("cases"),
        [mode] if mode == "local-sudo" && euid == "1100" => local("sudo-cases"),
        [mode] if mode == "local-password" && euid == "1100" => local("password"),
        [mode] if mode == "password" && euid == "1100" => {
            password::run();
            ExitCode::SUCCESS
        }
        [mode] if mode == "local-nh" && euid == "1100" => {
            nh::run();
            ExitCode::SUCCESS
        }
        [mode] if mode == "local-approval" && euid == "1100" => local("approval"),
        [mode] if mode == "local-secrets" && euid == "1100" => local("secrets"),
        [mode] if mode == "secrets" && euid == "1100" => {
            secrets::run();
            ExitCode::SUCCESS
        }
        [mode] if mode == "password-logs" && euid == "0" => {
            password::logs();
            ExitCode::SUCCESS
        }
        [mode] if mode == "logs" && euid == "0" => {
            secrets::logs();
            ExitCode::SUCCESS
        }
        [mode, name] if mode == "plugin" && euid == "1100" => {
            secrets::plugin(name);
            ExitCode::SUCCESS
        }
        [mode] if matches!(mode.as_str(), "cases" | "sudo-cases") && euid == "1100" => {
            if mode == "cases" {
                polkit::run();
            }
            cases::run();
            ExitCode::SUCCESS
        }
        [mode] if mode == "pam" && euid == "0" => authenticate(),
        [action, id, mode, rest @ ..] if action == "payload" && euid == "0" && valid_id(id) => {
            payload(id, mode, rest)
        }
        _ => ExitCode::FAILURE,
    }
}

fn authenticate() -> ExitCode {
    if env::var("PAM_USER").as_deref() != Ok("fixture")
        || env::var("PAM_SERVICE").as_deref() != Ok("sudo")
        || env::var("PAM_TYPE").as_deref() != Ok("auth")
    {
        return ExitCode::FAILURE;
    }
    if Path::new(WORK).join("hold-auth").is_file() {
        record_pid("auth-pending");
        let start = Instant::now();
        while !Path::new(WORK).join("release-auth").is_file() {
            if start.elapsed() > Duration::from_secs(15) {
                return ExitCode::FAILURE;
            }
            thread::sleep(Duration::from_millis(40));
        }
    }
    let mut events = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(Path::new(OBSERVE).join("auth"))
        .unwrap();
    events
        .set_permissions(fs::Permissions::from_mode(0o644))
        .unwrap();
    writeln!(events, "challenge").unwrap();
    ExitCode::SUCCESS
}

fn record_pid(name: &str) {
    let pid = std::process::id();
    let temporary = Path::new(OBSERVE).join(format!(".{pid}"));
    let mut file = fs::File::create_new(&temporary).unwrap();
    writeln!(file, "{pid}").unwrap();
    file.set_permissions(fs::Permissions::from_mode(0o644))
        .unwrap();
    // Publish a complete observation once, without replacing a previous invocation.
    fs::hard_link(&temporary, Path::new(OBSERVE).join(name)).unwrap();
    fs::remove_file(temporary).unwrap();
}

fn payload(id: &str, mode: &str, args: &[String]) -> ExitCode {
    assert_eq!(env::current_dir().unwrap(), Path::new(WORK));
    assert_eq!(args, ["", "a b", "c\nd", "\"quoted\""]);
    let (delay, status) = match mode {
        "quick" => (0, 0),
        "ok" => (400, 0),
        "fail" => (400, 7),
        "wait" => (15000, 0),
        _ => return ExitCode::FAILURE,
    };
    record_pid(&format!("{id}.started"));
    thread::sleep(Duration::from_millis(delay));
    record_pid(&format!("{id}.finished"));
    ExitCode::from(status)
}

fn local(suite: &str) -> ExitCode {
    let session = Session::start(
        "[overlay]\noutput='HEADLESS-1'\nhide_on_fullscreen=false\n[audit]\ninclude_impact=true\ninclude_arguments=true\ninclude_cwd=true\n",
    );
    let command = |program: &Path| session.command(program);
    let display = &session.display;
    if suite == "approval" {
        let (_connection, _pointer) = virtual_pointer::pointer(display);
        let result = command(&Path::new(SW).join("keyveil-ssh-probe"))
            .arg("approval")
            .status()
            .unwrap();
        return if result.success() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if !command(&env::current_exe().unwrap())
        .arg(suite)
        .status()
        .unwrap()
        .success()
    {
        if let Ok(history) = fs::read_to_string("/home/fixture/.local/state/keyveil/audit.jsonl") {
            for row in history.lines().rev().take(2) {
                let entry: serde_json::Value = serde_json::from_str(row).unwrap();
                eprintln!("KEYVEIL_VM last event={}", entry["event"]);
            }
        }
        eprintln!(
            "KEYVEIL_VM auth_seen={}",
            Path::new(OBSERVE).join("auth").is_file()
        );
        return ExitCode::FAILURE;
    }
    if matches!(suite, "cases" | "sudo-cases" | "password") {
        println!("KEYVEIL_VM_LOCAL_SUCCESS");
    } else {
        println!("KEYVEIL_INPUT_SUCCESS");
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_or_network_attached_guest_cannot_run_the_fixture() {
        assert!(allowed("keyveil-test-v1\n", "keyveil-test\n", &["lo"]));
        assert!(!allowed("", "keyveil-test\n", &["lo"]));
        assert!(!allowed("keyveil-test-v1\n", "desktop\n", &["lo"]));
        assert!(!allowed(
            "keyveil-test-v1\n",
            "keyveil-test\n",
            &["lo", "eth0"]
        ));
    }

    #[test]
    fn observations_use_distinct_safe_filenames() {
        assert!(valid_id("mcp-1"));
        for invalid in ["", "..", "/tmp/host", "a/b", "a.b", "one\ntwo"] {
            assert!(!valid_id(invalid));
        }
    }
}
