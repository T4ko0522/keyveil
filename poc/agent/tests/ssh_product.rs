//! Product SSH elevation in an isolated, loopback-only guest.
#[path = "../../microvm.rs"]
mod microvm;

#[test]
#[ignore = "requires KVM, Nix and debug product binaries"]
fn product_ssh_approval_and_execution() {
    let inputs = microvm::stage(
        env!("CARGO_BIN_EXE_ssh_product_guest"),
        &[
            "keyveil",
            "keyveild",
            "keyveil-polkit-agent",
            "keyveil-ssh-sudo",
        ],
    );
    let serial = microvm::run(
        "./poc/agent/vm/default.nix",
        &[
            "--arg".as_ref(),
            "testProduct".as_ref(),
            "true".as_ref(),
            "--argstr".as_ref(),
            "credentialDir".as_ref(),
            inputs.path().as_os_str(),
        ],
    );
    for event in [
        "denied",
        "approved",
        "exit-code",
        "cancelled",
        "audit",
        "complete",
    ] {
        assert!(
            microvm::has_marker(&serial, &format!("KEYVEIL_PRODUCT {event}")),
            "missing product result: {event}"
        );
    }
}
