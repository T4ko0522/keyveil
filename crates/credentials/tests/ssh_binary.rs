use std::process::{Command, Output};

fn invoke(args: &[&str], mode: Option<&std::ffi::OsStr>) -> Output {
    let runtime = tempfile::tempdir().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_keyveil-ssh-askpass"));
    command
        .env_clear()
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env("XDG_CONFIG_HOME", runtime.path())
        .args(args);
    if let Some(mode) = mode {
        command.env("SSH_ASKPASS_PROMPT", mode);
    }
    command.output().unwrap()
}

#[test]
fn invalid_arguments_fail_without_echoing_prompt() {
    for args in [&[][..], &["private prompt", "extra"][..]] {
        let result = invoke(args, None);
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        assert!(result.stderr.is_empty());
    }
}

#[test]
fn invalid_modes_fail_without_output() {
    for mode in ["", "unknown", "private canary"] {
        let result = invoke(&["private prompt"], Some(mode.as_ref()));
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        assert!(result.stderr.is_empty());
    }
}

#[test]
fn missing_daemon_does_not_produce_an_answer() {
    for mode in [None, Some("confirm".as_ref())] {
        let result = invoke(&["private prompt"], mode);
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        assert!(result.stderr.is_empty());
    }
}

#[test]
fn unmanaged_notification_is_rejected_without_an_answer() {
    let result = invoke(&["Touch key"], Some("none".as_ref()));
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    assert!(result.stderr.is_empty());
}

#[cfg(unix)]
#[test]
fn invalid_utf8_mode_is_rejected() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let result = invoke(&["private prompt"], Some(OsStr::from_bytes(b"\xff")));
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    assert!(result.stderr.is_empty());
}

#[cfg(unix)]
#[test]
fn invalid_utf8_argument_is_rejected() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let runtime = tempfile::tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_keyveil-ssh-askpass"))
        .env_clear()
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env("XDG_CONFIG_HOME", runtime.path())
        .arg(OsStr::from_bytes(b"\xff"))
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    assert!(result.stderr.is_empty());
}

#[test]
fn unmanaged_touch_notifier_cannot_request_a_display() {
    let result = invoke(
        &["Confirm user presence for key ED25519-SK SHA256:private-canary"],
        Some("none".as_ref()),
    );
    assert!(!result.status.success() && result.stdout.is_empty() && result.stderr.is_empty());
}
