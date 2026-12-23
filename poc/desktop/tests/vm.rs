//! Explicit opt-in. Runs two disposable accounts in a NixOS VM using real Polkit/PAM.
use std::{
    fs,
    io::Read,
    os::unix::process::CommandExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
unsafe extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
}
#[test]
#[ignore = "requires Nix, /dev/kvm, and cached NixOS VM dependencies"]
fn separate_users_authenticate_through_real_polkit_helper_and_pam() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let build = Command::new("nix-build")
        .current_dir(&root)
        .args([
            "--no-out-link",
            "--expr",
            "import ./poc/desktop/vm/default.nix {}",
        ])
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "VM derivation build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let derivation = String::from_utf8(build.stdout).unwrap();
    let binary = fs::read_dir(std::path::Path::new(derivation.trim()).join("bin"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let scratch = tempfile::tempdir().unwrap();
    let log = fs::File::create(scratch.path().join("serial")).unwrap();
    let mut child = Command::new(binary)
        .process_group(0)
        .current_dir(scratch.path())
        .env("QEMU_OPTS", "-no-reboot")
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .unwrap();
    let started = Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if started.elapsed() > Duration::from_secs(180) {
            unsafe {
                kill(-(child.id() as i32), 9);
            }
            child.wait().unwrap();
            panic!("disposable VM timed out");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let mut serial = String::new();
    fs::File::open(scratch.path().join("serial"))
        .unwrap()
        .read_to_string(&mut serial)
        .unwrap();
    for marker in [
        "KEYVEIL_VM uid=1001 authenticated=false helper_pam=true",
        "KEYVEIL_VM uid=1001 authenticated=true helper_pam=true",
        "KEYVEIL_VM uid=1002 authenticated=true helper_pam=true",
        "KEYVEIL_VM_SUCCESS",
    ] {
        assert!(
            serial.contains(marker),
            "VM did not report required result {marker}"
        );
    }
}
