//! Only the disposable guest's compositor and credentials receive these values.
#[path = "../../../../../virtual_keyboard.rs"]
mod device;
mod helpers;
mod plugins;
mod polkit;
mod systemd;

use super::{Process, SW, samples, status, wait_for};
use std::{
    env, fs,
    io::ErrorKind,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Submit,
    Cancel,
    Lock,
    Disconnect,
}

impl Action {
    fn sequence() -> impl Iterator<Item = (Self, &'static str)> {
        [Self::Submit, Self::Cancel, Self::Lock, Self::Disconnect]
            .into_iter()
            .flat_map(|action| [(action, samples::FIRST), (Self::Submit, samples::NEXT)])
    }
}

fn check_clean(bytes: &[u8]) {
    assert!(samples::clean(bytes), "dummy input in diagnostics");
}

pub(super) fn logs() {
    // Run after the test session has closed. Never forward the guest journal.
    let result = Command::new(format!("{SW}/journalctl"))
        .args(["--boot", "--no-pager", "--quiet", "--output=cat"])
        .output()
        .unwrap();
    assert!(result.status.success());
    check_clean(&result.stdout);
    assert!(
        result
            .stdout
            .windows(b"KEYVEIL_INPUT_SUCCESS".len())
            .any(|s| s == b"KEYVEIL_INPUT_SUCCESS")
    );
    println!("KEYVEIL_LOGS_CLEAN");
}

pub(super) fn run() {
    // Unlike the helpers, this parent must still be inspectable by its children.
    assert!(fs::read_link("/proc/self/exe").is_ok());
    assert!(!core_disabled(
        &fs::read_to_string("/proc/self/limits").unwrap()
    ));
    // Report failures across independent helpers in one boot. No failed case
    // may produce the completion marker checked by the host.
    let mut passed = std::panic::catch_unwind(helpers::pinentry).is_ok();
    for name in ["age-plugin-yubikey", "pkcs11-tool", "yubico-piv-tool"] {
        println!("KEYVEIL_INPUT helper={name}");
        let mut parent = Process(
            Command::new(format!("{SW}/{name}"))
                .args(["plugin", name])
                .spawn()
                .unwrap(),
        );
        passed &= parent
            .wait_with_limit("plugin suite", Duration::from_secs(60))
            .success();
    }
    println!("KEYVEIL_INPUT helper=systemd");
    passed &= std::panic::catch_unwind(systemd::run).is_ok();
    println!("KEYVEIL_INPUT helper=polkit");
    passed &= std::panic::catch_unwind(polkit::run).is_ok();
    passed &= std::panic::catch_unwind(helpers::askpass).is_ok();
    assert!(passed, "input checks failed");
    let state = Path::new("/home/fixture/.local/state/keyveil");
    if state.is_dir() {
        for file in fs::read_dir(state).unwrap() {
            let file = file.unwrap();
            if file.file_type().unwrap().is_file() {
                check_clean(&fs::read(file.path()).unwrap());
            }
        }
    }
    wait_idle();
}

pub(super) fn plugin(name: &str) {
    let path = env::current_exe().unwrap();
    assert_eq!(path.file_name().unwrap(), name);
    plugins::run(name);
}

fn wait_idle() {
    wait_for("return to idle", || status()["state"] == "idle");
}

fn core_disabled(limits: &str) -> bool {
    limits
        .lines()
        .filter_map(|line| line.strip_prefix("Max core file size"))
        .any(|values| values.split_whitespace().take(2).eq(["0", "0"]))
}

fn check_protected(pid: u32) {
    let limits = fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
    assert!(core_disabled(&limits), "core limits not zero");
    let exe = fs::read_link(format!("/proc/{pid}/exe"));
    assert!(
        matches!(exe, Err(err) if err.kind() == ErrorKind::PermissionDenied),
        "same-UID observer could read helper executable"
    );
}

fn children(parent: u32) -> Vec<u32> {
    fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse::<u32>().ok()?;
            let status = fs::read_to_string(entry.path().join("status")).ok()?;
            let ppid = status
                .lines()
                .find_map(|line| line.strip_prefix("PPid:"))?
                .trim()
                .parse::<u32>()
                .ok()?;
            (ppid == parent).then_some(pid)
        })
        .collect()
}

fn exercise(child: &mut Process, action: Action, text: &str) {
    wait_interaction(child);
    enter(action, text);
}

fn wait_interaction(child: &mut Process) {
    wait_for("interaction", || {
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "helper exited before interaction"
        );
        let snapshot = status();
        snapshot["state"] == "active" && snapshot["kind"] == "Interaction"
    });
    check_protected(child.0.id());
}

fn enter(action: Action, text: &str) {
    type_input(action, text, &keyboard());
}

fn keyboard() -> impl Fn(u32) {
    let runtime = env::var_os("XDG_RUNTIME_DIR").unwrap();
    let socket = env::var_os("WAYLAND_DISPLAY").unwrap();
    let (connection, keyboard) = device::keyboard(Path::new(&socket), Path::new(&runtime));
    let start = Instant::now();
    move |code| {
        let ms = start.elapsed().as_millis() as u32;
        keyboard.key(ms, code, 1);
        keyboard.key(ms + 1, code, 0);
        connection.roundtrip().unwrap();
        thread::sleep(Duration::from_millis(42));
    }
}

fn type_input(action: Action, text: &str, key: &impl Fn(u32)) {
    println!("KEYVEIL_INPUT action={action:?}");
    // The lease may precede the first rendered frame by seconds on a cold boot.
    wait_for("prompt frame", || {
        assert_eq!(
            status()["state"],
            "active",
            "interaction ended before showing input"
        );
        frame().0 > 40
    });
    thread::sleep(Duration::from_millis(350));
    assert!(
        Command::new(format!("{SW}/keyveil"))
            .arg("focus")
            .status()
            .unwrap()
            .success(),
        "focus rejected, state={}",
        status()["state"]
    );
    thread::sleep(Duration::from_millis(450));
    let before = frame().1;
    for byte in text.bytes() {
        assert!(byte.is_ascii_digit());
        key(if byte == b'0' {
            11
        } else {
            u32::from(byte - b'1') + 2
        });
    }
    let started = Instant::now();
    loop {
        let after = frame().1;
        if after > before + 20 {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "no field change after input"
        );
        thread::sleep(Duration::from_millis(30));
    }
    match action {
        Action::Submit => key(28),
        Action::Cancel => key(1),
        Action::Lock => {
            let session = env::var("XDG_SESSION_ID").unwrap();
            assert!(
                Command::new(format!("{SW}/loginctl"))
                    .args(["lock-session", &session])
                    .status()
                    .unwrap()
                    .success()
            );
        }
        Action::Disconnect => (), // The caller owns the response channel.
    }
}

fn frame() -> (usize, usize) {
    // Inspect only the test compositor in memory. Leave no screenshot on disk.
    let output = Command::new(format!("{SW}/grim"))
        .args(["-o", "HEADLESS-1", "-t", "ppm", "-"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let pixels = output.stdout.splitn(4, |b| *b == b'\n').nth(3).unwrap();
    assert_eq!(pixels.len(), 1280 * 720 * 3);
    let rows = pixels.as_chunks::<3>().0.as_chunks::<1280>().0;
    let header = rows[..45]
        .iter()
        .flat_map(|row| &row[340..940])
        .filter(|p| p[0] > 170)
        .count();
    let field = rows[65..225]
        .iter()
        .flat_map(|row| &row[354..630])
        .filter(|p| p[0] > 170)
        .count();
    (header, field)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_core_limits_must_be_zero() {
        assert!(core_disabled("Max core file size    0     0   bytes"));
        for invalid in [
            "",
            "Max core file size 0",
            "Max core file size 0 unlimited",
            "Max core file size 20 0",
            "Max file size 0 0",
        ] {
            assert!(!core_disabled(invalid));
        }
    }
}
