use super::*;
use std::ffi::OsStr;

const WRAPPER: &str = "/test/keyveil-ssh";

fn command(args: &[&str], interactive: bool) -> Command {
    let args: Vec<_> = args.iter().map(OsString::from).collect();
    let cmd = launch(Path::new("ssh"), Path::new(WRAPPER), &args, || interactive);
    assert!(cmd.get_args().eq(&args));
    cmd
}

#[test]
fn interactive_login_uses_keyveil_and_pins_its_openssh() {
    let cmd = command(&["-F", "none", "-p", "22", "user@example.invalid"], true);
    assert_eq!(cmd.get_program(), WRAPPER);
    assert!(
        cmd.get_envs()
            .any(|(k, v)| k == "KEYVEIL_SSH_PROGRAM" && v == Some(OsStr::new("ssh")))
    );
}

#[test]
fn automation_and_other_modes_only_use_openssh() {
    let plain = command(&["user@example.invalid"], false);
    assert_eq!(plain.get_program(), "ssh");
    assert_eq!(plain.get_envs().count(), 0);
    for args in [
        &["-V"][..],
        &["-G", "server"],
        &["-Q", "key"],
        &["-T", "git@host"],
        &["-nN", "-L8080:host:80", "server"],
        &["-W", "host:22", "jump"],
        &["-O", "check", "server"],
        &["-s", "server", "sftp"],
        &["-E", "log", "server"],
        &["-o", "PermitLocalCommand=no", "server"],
        &["-oLocalCommand=true", "server"],
        &["--connected", "1"],
        &["server", "ls"],
        &["git@host", "git-upload-pack '/repo'"],
        &["server", "rsync", "--server", "--sender"],
        &["-p", "22", "server", "-V"],
    ] {
        let cmd = command(args, true);
        assert_eq!(cmd.get_program(), "ssh", "{args:?}");
        assert_eq!(cmd.get_envs().count(), 0);
    }
}

#[test]
fn openssh_resolves_per_host_settings_including_includes() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    let included = dir.path().join("hosts");
    fs::write(&config, format!("Include {}\n", included.display())).unwrap();
    fs::write(
        included,
        "\
Host local
  LocalCommand echo already-configured
  PermitLocalCommand yes
Host disabled
  LocalCommand echo must-stay-disabled
  PermitLocalCommand no
Host batch
  BatchMode yes
Host remote
  RemoteCommand uptime
Host tunnel
  SessionType none
Host pipe
  RequestTTY no
Host fork
  ForkAfterAuthentication yes
  StdinNull yes
",
    )
    .unwrap();
    let config = config.to_str().unwrap();
    for host in [
        "local", "disabled", "batch", "remote", "tunnel", "pipe", "fork",
    ] {
        let cmd = command(&["-F", config, host], true);
        assert_eq!(cmd.get_program(), "ssh", "{host}");
        assert_eq!(cmd.get_envs().count(), 0);
    }
    let cmd = command(
        &["-F", config, "-vvi/path with spaces", "-p22", "plain"],
        true,
    );
    assert_eq!(cmd.get_program(), WRAPPER);
}

#[test]
fn an_invalid_configuration_is_left_for_ssh_to_report() {
    let cmd = command(
        &["-F", "/nonexistent/keyveil-ssh-config", "example.invalid"],
        true,
    );
    assert_eq!(cmd.get_program(), "ssh");
}

#[test]
fn match_exec_is_reserved_for_the_actual_connection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    std::fs::write(&path,
        "Match host dynamic exec \"true\"\n  Port 2222\nMatch host inverse !exec \"true\"\n  Port 2223\n",
    ).unwrap();
    for host in ["dynamic", "inverse"] {
        let cmd = command(&["-F", path.to_str().unwrap(), host], true);
        assert_eq!(cmd.get_program(), "ssh");
        assert_eq!(cmd.get_envs().count(), 0);
    }
    assert_eq!(
        command(&["-F", path.to_str().unwrap(), "plain"], true).get_program(),
        WRAPPER
    );
}

#[test]
fn a_one_shot_config_is_only_read_by_the_actual_connection() {
    let cmd = command(&["-F", "/dev/stdin", "host"], true);
    assert_eq!(cmd.get_program(), "ssh");
}
