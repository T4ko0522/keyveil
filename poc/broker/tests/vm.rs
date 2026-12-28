#[path = "../../microvm.rs"]
mod microvm;

#[test]
#[ignore = "build and boot a disposable NixOS guest on x86_64 Linux with KVM"]
fn isolated_services_enforce_the_broker_contract() {
    let inputs = microvm::stage(env!("CARGO_BIN_EXE_keyveil-broker-poc"), &[]);
    let serial = microvm::run(
        "./poc/broker/vm/default.nix",
        &[
            "--argstr".as_ref(),
            "probeDir".as_ref(),
            inputs.path().as_os_str(),
        ],
    );
    for marker in [
        "P17_BROKER",
        "P17_SAME_UID",
        "P17_LAUNCH",
        "P17_INPUT",
        "P17_REVOKE",
        "P17_RESTART",
        "P17_DONE",
    ] {
        assert!(microvm::has_marker(&serial, marker), "missing {marker}");
        println!("{marker}");
    }
}
