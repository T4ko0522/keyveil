//! Switch only the two immutable generations shipped inside the offline guest.
use super::{SW, wait_for};
use serde_json::Value;
use std::{
    env, fs,
    os::unix::{
        fs::{FileTypeExt, MetadataExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn desktop(program: impl AsRef<Path>, args: &[&str]) -> Output {
    Command::new(program.as_ref())
        .uid(1100)
        .gid(100)
        .env_clear()
        .env("PATH", format!("/run/wrappers/bin:{SW}"))
        .env("HOME", "/home/fixture")
        .env("LD_LIBRARY_PATH", env::var_os("KEYVEIL_TEST_LIBS").unwrap())
        .current_dir("/home/fixture")
        .args(args)
        .output()
        .unwrap()
}

fn inventory(enabled: bool, pam: &[u8]) {
    assert!(fs::read("/etc/pam.d/sudo").unwrap() == pam);
    let out = desktop(format!("{SW}/keyveil"), &["integrations", "--json"]);
    assert!(out.status.success());
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    for (name, role) in [
        ("sudo.ai", "sudo"),
        ("sudo", "sudo-input"),
        ("gpg", "gpg"),
        ("ssh", "ssh"),
        ("git", "git"),
    ] {
        let path = format!("/run/keyveil-{role}-1100.sock");
        assert_eq!(Path::new(&path).try_exists().unwrap(), enabled);
        if enabled {
            let m = fs::symlink_metadata(&path).unwrap();
            assert!(m.file_type().is_socket());
            assert_eq!((m.uid(), m.mode() & 0o777), (1100, 0o600));
        }
        let expected = if enabled { "socket" } else { "unavailable" };
        assert_eq!(report[format!("{name}.broker")], expected);
    }
    for path in [
        "/run/keyveil-credential-lease.sock",
        "/run/keyveil-sudo-source.sock",
        "/var/lib/keyveil-gpg/S.gpg-agent",
        "/etc/keyveil/git.json",
        "/etc/keyveil/ssh.json",
    ] {
        assert_eq!(Path::new(path).try_exists().unwrap(), enabled, "{path}");
    }
    // Listeners without an active display must not authorize an operation.
    let out = desktop(format!("{SW}/keyveil-ssh-add"), &["fixture"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

fn switch(system: &Path) {
    assert_eq!(system.parent(), Some(Path::new("/nix/store")));
    let out = Command::new(system.join("bin/switch-to-configuration"))
        .arg("test")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "switch returned {:?}",
        out.status.code()
    );
    assert_eq!(fs::canonicalize("/run/current-system").unwrap(), system);
}

fn active(unit: &str) -> bool {
    Command::new(format!("{SW}/systemctl"))
        .args(["is-active", "--quiet", unit])
        .output()
        .unwrap()
        .status
        .success()
}

fn fuse() {
    let source = Path::new("/run/keyveil-tests/Keyveil.AppImage");
    if !source.try_exists().unwrap() {
        return;
    }
    let image = Path::new("/opt/Keyveil.AppImage");
    fs::create_dir_all(image.parent().unwrap()).unwrap();
    fs::copy(source, image).unwrap();
    fs::set_permissions(image, fs::Permissions::from_mode(0o555)).unwrap();
    let out = desktop(image, &["integrations", "--json"]);
    assert!(
        out.status.success(),
        "FUSE returned {:?}",
        out.status.code()
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["sudo.ai.broker"], "unavailable");
    fs::remove_file(image).unwrap();
    println!("DIST_FUSE");
}

pub(super) fn test() {
    let initial = fs::canonicalize("/run/current-system").unwrap();
    let target = PathBuf::from(
        fs::read_to_string("/etc/keyveil-test-target")
            .unwrap()
            .trim(),
    );
    assert_ne!(initial, target);
    let pam = fs::read("/etc/pam.d/sudo").unwrap();
    inventory(false, &pam);
    println!("DIST_BASE");
    switch(&target);
    inventory(true, &pam);
    println!("DIST_ENABLED");
    let agents = ["keyveil-ssh-agent.service", "keyveil-gpg-agent.service"];
    let out = Command::new(format!("{SW}/systemctl"))
        .arg("start")
        .args(agents)
        .output()
        .unwrap();
    assert!(out.status.success());
    wait_for("agents", || {
        agents.iter().all(|name| active(name)) && Path::new("/run/keyveil-ssh/agent.sock").exists()
    });
    let sentinel = Path::new("/var/lib/keyveil-ssh/keys/fixture-test");
    fs::write(sentinel, b"retained").unwrap();
    println!("DIST_AGENTS");
    switch(&initial);
    inventory(false, &pam);
    assert!(agents.iter().all(|name| !active(name)));
    assert!(
        !Path::new("/run/keyveil-ssh/agent.sock")
            .try_exists()
            .unwrap()
    );
    assert_eq!(fs::read(sentinel).unwrap(), b"retained");
    println!("DIST_RESTORED");
    fuse();
    println!("DIST_OK");
}
