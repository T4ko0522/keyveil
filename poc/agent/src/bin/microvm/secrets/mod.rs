//! Only the disposable guest's compositor and credentials receive these values.
pub(super) mod input;
use input::{Action, enter};
mod helpers;
mod plugins;
mod polkit;
mod systemd;

use super::{Process, SW, samples, status, wait_for};
use std::{env, fs, io::ErrorKind, path::Path, process::Command, time::Duration};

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
