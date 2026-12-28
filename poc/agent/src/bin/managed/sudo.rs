//! Exercise stock sudo -A and a guest-only PAM conversation.
use super::{
    input::{Action, enter},
    samples,
    session::{Process, SW, wait_for},
    status,
};
use std::{
    env,
    io::{self, Read},
    os::unix::net::UnixStream,
    process::{Command, ExitCode, Stdio},
    thread,
    time::Duration,
};
const SUDO: &str = "/run/wrappers/bin/sudo";

pub(super) fn pam() -> ExitCode {
    let mut bytes = Vec::new();
    io::stdin().take(128).read_to_end(&mut bytes).unwrap();
    if bytes.last() == Some(&0) {
        bytes.pop();
    }
    if bytes == samples::FIRST.as_bytes() {
        std::fs::write("/run/keyveil-pam-observed", "ok").unwrap();
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn check(args: &[&str], action: Option<Action>) -> bool {
    let mut child = Process(
        Command::new(SUDO)
            .env("SUDO_ASKPASS", format!("{SW}/keyveil-sudo-askpass"))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    if let Some(action) = action {
        wait_for("sudo dialog", || {
            assert!(
                child.0.try_wait().unwrap().is_none(),
                "sudo stopped before showing a dialog"
            );
            status()["kind"] == "Interaction"
        });
        enter(action, samples::FIRST);
        if action == Action::Disconnect {
            child.0.kill().unwrap();
        }
    }
    let result = child.wait("sudo");
    let mut output = Vec::new();
    child
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut output)
        .unwrap();
    assert!(output.is_empty());
    child
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_end(&mut output)
        .unwrap();
    assert!(samples::clean(&output));
    if action == Some(Action::Lock) {
        assert!(
            Command::new(format!("{SW}/loginctl"))
                .args(["unlock-session", &env::var("XDG_SESSION_ID").unwrap()])
                .status()
                .unwrap()
                .success()
        );
    }
    wait_for("idle", || status()["state"] == "idle");
    thread::sleep(Duration::from_millis(250));
    result.success()
}

pub(super) fn payload() {
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open("/run/keyveil-payload")
        .unwrap();
    std::io::Write::write_all(&mut file, b"1").unwrap();
}

pub(super) fn test() {
    let dest = env::current_exe().unwrap();
    let ask = ["-A", "--", dest.to_str().unwrap(), "sudo-payload"];
    let cached = ["-n", "--", ask[2], ask[3]];
    assert_eq!(
        UnixStream::connect("/run/keyveil-sudo-source.sock")
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    let direct = Command::new(format!("{SW}/keyveil-sudo-askpass"))
        .arg("sudo")
        .output()
        .unwrap();
    assert!(!direct.status.success() && direct.stdout.is_empty() && status()["state"] == "idle");
    println!("SUDO_SOURCE_PRIVATE");
    thread::sleep(Duration::from_millis(300));
    for (action, event) in [(Action::Cancel, "SUDO_CANCEL"), (Action::Lock, "SUDO_LOCK")] {
        assert!(!check(&ask, Some(action)));
        assert!(!check(&cached, None));
        assert!(!std::path::Path::new("/run/keyveil-payload").exists());
        println!("{event}");
    }
    assert!(check(&ask, Some(Action::Submit)));
    assert!(std::path::Path::new("/run/keyveil-pam-observed").exists());
    assert_eq!(std::fs::read("/run/keyveil-payload").unwrap(), b"1");
    println!("SUDO_PAM");
    assert!(check(&cached, None));
    println!("SUDO_CACHE");
    assert!(check(&["-k"], None));
    assert!(!check(&cached, None));
    assert_eq!(std::fs::read("/run/keyveil-payload").unwrap(), b"11");
    println!("SUDO_REVOKED");
}
