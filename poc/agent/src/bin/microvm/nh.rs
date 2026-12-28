//! Two prebuilt guest generations. No host profile or network is visible.
use super::{OBSERVE, Process, SW, Session, password, samples, status, wait_for};
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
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
    let password_auth = Path::new("/etc/keyveil-nh-password-test").is_file();
    let switch = |submit: Option<bool>| {
        let mut child = Process(
            session
                .command(&Path::new(SW).join("nh"))
                .args(["os", "switch"])
                .arg(&after)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        if let Some(submit) = submit {
            password::prompt(&mut child, None);
            password::enter(&session.display, samples::FIRST, submit);
        }
        let result = child.wait_with_limit("nh switch", Duration::from_secs(120));
        wait_for("idle after nh", || status()["state"] == "idle");
        result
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
    assert!(!switch(None).success());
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

    if password_auth {
        assert!(!switch(Some(false)).success());
        assert_eq!(current.canonicalize().unwrap(), before);
        assert_eq!(profile.canonicalize().ok(), original_profile);
        assert!(!Path::new("/etc/keyveil-nh-applied").exists());
        let cancelled = events();
        assert_eq!(cancelled.len(), 4);
        assert_ne!(cancelled[0]["id"], cancelled[2]["id"]);
        assert_eq!(cancelled[2]["id"], cancelled[3]["id"]);
        assert_eq!(cancelled[2]["event"]["stage"], "received");
        assert_eq!(cancelled[3]["event"]["stage"], "finished");
        assert_eq!(cancelled[3]["event"]["result"], "cancelled");
        assert_eq!(cancelled[3]["event"]["reason"], "user");
        println!("NH_PASSWORD_CANCELLED");
    }
    let display = std::os::unix::net::UnixStream::connect(path).unwrap();
    let guard = keyveil_daemon::logind::DisplaySession::verify(
        &display,
        1100,
        "keyveil-compositor.service",
    )
    .unwrap();
    let result = switch(password_auth.then_some(true));
    assert!(
        guard.active(),
        "display session was revoked during activation"
    );
    assert!(result.success());
    if password_auth {
        assert_eq!(auth(), 0);
        assert!(samples::clean(
            &fs::read("/home/fixture/.local/state/keyveil/audit.jsonl").unwrap()
        ));
        println!("NH_PASSWORD_SUCCESS");
    } else {
        assert_eq!(auth(), 1);
    }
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
    assert_eq!(history.len(), if password_auth { 6 } else { 4 });
    let success = &history[history.len() - 2..];
    assert_ne!(history[0]["id"], success[0]["id"]);
    assert_eq!(success[0]["id"], success[1]["id"]);
    assert_eq!(success[0]["use_auth_cache"], false);
    assert_eq!(success[0]["event"]["stage"], "received");
    assert_eq!(success[1]["event"]["stage"], "finished");
    assert_eq!(success[1]["event"]["result"], "success");
    assert_eq!(success[1]["event"]["exit_code"], 0);
    println!("NH_HISTORY_VERIFIED");
}
