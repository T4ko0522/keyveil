//! Two prebuilt guest generations. No host profile or network is visible.
use super::{OBSERVE, SW, Session, status, wait_for};
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

fn events() -> Vec<Value> {
    fs::read_to_string("/home/fixture/.local/state/keyveil/audit.jsonl")
        .unwrap_or_default()
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap())
        .filter(|row| row["type"] == "plugin-sudo")
        .collect()
}

pub(super) fn run() {
    let current = Path::new("/run/current-system");
    let profile = Path::new("/nix/var/nix/profiles/system");
    let path = Path::new("/run/keyveil-compositor/selected");
    let before = current.canonicalize().unwrap();
    let original_profile = profile.canonicalize().ok();
    let after = PathBuf::from(fs::read_to_string("/etc/keyveil-nh-target").unwrap().trim());
    assert_eq!(after.parent(), Some(Path::new("/nix/store")));
    assert_ne!(before, after);
    assert!(before.join("sw/bin/tree").is_file());
    assert!(!before.join("sw/bin/hello").exists());
    assert!(after.join("bin/switch-to-configuration").is_file());
    let session = Session::start("[agent_sudo]\nuse_auth_cache=true\n");
    assert!(
        session
            .command(Path::new("nix"))
            .args(["path-info", "--offline"])
            .arg(&before)
            .arg(&after)
            .output()
            .unwrap()
            .status
            .success(),
        "guest Nix database is not ready"
    );
    let switch = || {
        let output = session
            .command(&Path::new(SW).join("nh"))
            .args(["os", "switch"])
            .arg(&after)
            .output()
            .unwrap();
        wait_for("idle after nh", || status()["state"] == "idle");
        output.status
    };
    let auth = || {
        fs::read_to_string(Path::new(OBSERVE).join("auth"))
            .unwrap_or_default()
            .lines()
            .count()
    };
    assert_eq!(auth(), 0);
    assert!(events().is_empty());
    println!("NH_READY");

    let original = fs::read_link(path).unwrap();
    fs::remove_file(path).unwrap();
    assert!(!switch().success());
    let rejected = events();
    assert_eq!(rejected.len(), 2);
    assert_eq!(rejected[0]["id"], rejected[1]["id"]);
    assert_eq!(rejected[0]["event"]["stage"], "received");
    assert_eq!(rejected[1]["event"]["stage"], "finished");
    assert_eq!(rejected[1]["event"]["reason"], "unavailable");
    assert_eq!(auth(), 0);
    assert_eq!(current.canonicalize().unwrap(), before);
    assert_eq!(profile.canonicalize().ok(), original_profile);
    symlink(original, path).unwrap();
    println!("NH_REJECTED");

    let display = std::os::unix::net::UnixStream::connect(path).unwrap();
    let guard = keyveil_daemon::logind::DisplaySession::verify(
        &display,
        1100,
        "keyveil-compositor.service",
    )
    .unwrap();
    let result = switch();
    assert!(
        guard.active(),
        "display session was revoked during activation"
    );
    assert!(result.success());
    assert_eq!(auth(), 1);
    println!("NH_SWITCHED");
    assert_eq!(current.canonicalize().unwrap(), after);
    assert_eq!(profile.canonicalize().unwrap(), after);
    assert_eq!(
        fs::read_to_string("/etc/keyveil-nh-applied").unwrap(),
        "second\n"
    );
    assert!(current.join("sw/bin/hello").is_file());
    assert!(!current.join("sw/bin/tree").exists());
    println!("NH_PROFILE_VERIFIED");
    let history = events();
    assert_eq!(history.len(), 4);
    assert_ne!(history[0]["id"], history[2]["id"]);
    assert_eq!(history[2]["id"], history[3]["id"]);
    assert_eq!(history[2]["use_auth_cache"], false);
    assert_eq!(history[2]["event"]["stage"], "received");
    assert_eq!(history[3]["event"]["stage"], "finished");
    assert_eq!(history[3]["event"]["result"], "success");
    assert_eq!(history[3]["event"]["exit_code"], 0);
    println!("NH_HISTORY_VERIFIED");
}
