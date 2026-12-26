//! Exercise the real confirmation overlay and sshd only in an ephemeral guest.
#[path = "../../microvm.rs"]
mod microvm;

#[test]
#[ignore = "requires KVM, Nix and the debug CLI, daemon, SSH AskPass and Polkit agent"]
fn each_remote_elevation_requires_its_own_local_click() {
    let inputs = microvm::stage(
        env!("CARGO_BIN_EXE_microvm"),
        &[
            "keyveil",
            "keyveild",
            "keyveil-ssh-askpass",
            "keyveil-polkit-agent",
        ],
    );
    let serial = microvm::run(
        "./poc/agent/vm/default.nix",
        &[
            "--arg".as_ref(),
            "testApproval".as_ref(),
            "true".as_ref(),
            "--argstr".as_ref(),
            "credentialDir".as_ref(),
            inputs.path().as_os_str(),
        ],
    );
    for location in serial
        .lines()
        .filter_map(|line| line.split_once("panicked at "))
    {
        eprintln!("guest panic at {}", location.1);
    }
    for event in [
        "local-denied",
        "pam-denied",
        "reauthenticated",
        "cached-denied",
        "cache-approved",
        "other-host-denied",
        "other-user-denied",
        "replay-denied",
        "disconnected",
        "after-start-unknown",
        "complete",
    ] {
        assert!(
            microvm::has_marker(&serial, &format!("KEYVEIL_APPROVAL {event}")),
            "missing SSH approval result: {event}"
        );
    }
}
