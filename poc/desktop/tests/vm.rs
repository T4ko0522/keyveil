//! Explicit opt-in. Runs two disposable accounts using real Polkit/PAM.
#[path = "../../microvm.rs"]
mod microvm;

#[test]
#[ignore = "requires Nix, /dev/kvm, and microvm.nix dependencies"]
fn separate_users_authenticate_through_real_polkit_helper_and_pam() {
    let serial = microvm::run("./poc/desktop/vm/default.nix", &[]);
    for marker in [
        "KEYVEIL_VM uid=1001 authenticated=false helper_pam=true",
        "KEYVEIL_VM uid=1001 authenticated=true helper_pam=true",
        "KEYVEIL_VM uid=1002 authenticated=true helper_pam=true",
        "KEYVEIL_VM_SUCCESS",
    ] {
        assert!(
            microvm::has_marker(&serial, marker),
            "VM did not report {marker}"
        );
    }
}
