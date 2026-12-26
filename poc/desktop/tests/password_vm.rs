//! Explicit opt-in for the privileged systemd reply path in a disposable microVM.
use std::{ffi::OsStr, fs};

#[path = "../../microvm.rs"]
mod microvm;

#[test]
#[ignore = "requires KEYVEIL_SYSTEMD_AGENT, Nix, KVM, and microvm.nix dependencies"]
fn authorized_user_replies_to_root_queries_and_other_user_is_denied() {
    let agent = fs::canonicalize(std::env::var_os("KEYVEIL_SYSTEMD_AGENT").unwrap()).unwrap();
    let log = microvm::run(
        "./poc/desktop/password-vm/default.nix",
        &[
            OsStr::new("--argstr"),
            OsStr::new("agent"),
            agent.as_os_str(),
        ],
    );
    let failures = log
        .lines()
        .filter_map(|line| {
            let (_, value) = line.split_once("KEYVEIL_PASSWORD_VM failure-stage=")?;
            Some(
                value
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect::<String>(),
            )
        })
        .collect::<Vec<_>>();
    for marker in [
        "KEYVEIL_PASSWORD_VM uid=1001 answer=true",
        "KEYVEIL_PASSWORD_VM uid=1001 cancel=true",
        "KEYVEIL_PASSWORD_VM uid=1002 denied=true",
        "KEYVEIL_PASSWORD_VM_SUCCESS",
    ] {
        assert!(
            microvm::has_marker(&log, marker),
            "VM did not report {marker}, failure stages {failures:?}"
        );
    }
}
