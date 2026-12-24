//! Explicit opt-in for the privileged systemd reply path in a disposable VM.
use std::{
    fs,
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

unsafe extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
}

struct Vm(Child);
impl Drop for Vm {
    fn drop(&mut self) {
        unsafe { kill(-(self.0.id() as i32), 9) };
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "requires KEYVEIL_SYSTEMD_AGENT, Nix, KVM, and cached NixOS VM dependencies"]
fn authorized_user_replies_to_root_queries_and_other_user_is_denied() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let agent = fs::canonicalize(std::env::var_os("KEYVEIL_SYSTEMD_AGENT").unwrap()).unwrap();
    let build = Command::new("nix-build")
        .current_dir(repo)
        .args([
            "--no-out-link",
            "./poc/desktop/password-vm/default.nix",
            "--argstr",
            "agent",
        ])
        .arg(agent)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "password VM build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let path = String::from_utf8(build.stdout).unwrap();
    let runner = fs::read_dir(std::path::Path::new(path.trim()).join("bin"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let scratch = tempfile::tempdir().unwrap();
    let serial = fs::File::create(scratch.path().join("serial")).unwrap();
    let mut vm = Vm(Command::new(runner)
        .process_group(0)
        .current_dir(scratch.path())
        .env("QEMU_OPTS", "-no-reboot")
        .stdin(Stdio::null())
        .stdout(serial.try_clone().unwrap())
        .stderr(serial)
        .spawn()
        .unwrap());
    let deadline = Instant::now() + Duration::from_secs(180);
    while vm.0.try_wait().unwrap().is_none() {
        let bytes = fs::read(scratch.path().join("serial")).unwrap();
        let log = String::from_utf8_lossy(&bytes);
        if log.contains("KEYVEIL_PASSWORD_VM_SUCCESS")
            || log.contains("KEYVEIL_PASSWORD_VM failure-stage=")
        {
            break;
        }
        assert!(Instant::now() < deadline, "password VM timed out");
        std::thread::sleep(Duration::from_millis(100));
    }
    let bytes = fs::read(scratch.path().join("serial")).unwrap();
    let log = String::from_utf8_lossy(&bytes);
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
            log.contains(marker),
            "VM did not report {marker}, failure stages {failures:?}"
        );
    }
}
