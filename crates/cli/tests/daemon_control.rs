//! Explicit integration probe against separately built binaries.
use std::{
    env, fs,
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn command(binary: &Path, root: &Path) -> Command {
    let mut command = Command::new(binary);
    command
        .env_clear()
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root)
        .env("XDG_RUNTIME_DIR", root)
        .env("PATH", "/nonexistent")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}
fn output(mut command: Command) -> Output {
    let mut child = Running(command.spawn().unwrap());
    let started = Instant::now();
    loop {
        if child.0.try_wait().unwrap().is_some() {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "CLI did not terminate"
        );
        thread::sleep(Duration::from_millis(10));
    }
    use std::io::Read;
    let status = child.0.wait().unwrap();
    let mut stdout = Vec::new();
    child
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut stdout)
        .unwrap();
    Output {
        status,
        stdout,
        stderr: Vec::new(),
    }
}
fn invoke(cli: &Path, root: &Path, args: &[&str]) -> Output {
    let mut child = command(cli, root);
    child.args(args);
    output(child)
}

#[test]
#[ignore = "requires KEYVEIL_TEST_CLI and KEYVEIL_TEST_DAEMON pointing to built binaries"]
fn status_watch_and_configuration_controls_use_a_real_daemon() {
    let cli = fs::canonicalize(env::var_os("KEYVEIL_TEST_CLI").expect("KEYVEIL_TEST_CLI")).unwrap();
    let daemon =
        fs::canonicalize(env::var_os("KEYVEIL_TEST_DAEMON").expect("KEYVEIL_TEST_DAEMON")).unwrap();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        Scratch(env::temp_dir().join(format!("keyveil-control-{}-{stamp}", std::process::id())));
    fs::create_dir(&root.0).unwrap();
    fs::set_permissions(&root.0, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(root.0.join("keyveil")).unwrap();
    fs::set_permissions(root.0.join("keyveil"), fs::Permissions::from_mode(0o700)).unwrap();
    let config = root.0.join("keyveil/config.toml");
    fs::write(&config, "[logging]\nlevel='off'\n").unwrap();
    let mut daemon = Running(command(&daemon, &root.0).spawn().unwrap());
    let started = Instant::now();
    while !root.0.join("keyveil/daemon.sock").exists() {
        assert!(daemon.0.try_wait().unwrap().is_none(), "daemon exited");
        assert!(started.elapsed() < Duration::from_secs(5), "socket missing");
        thread::sleep(Duration::from_millis(10));
    }
    let initial = invoke(&cli, &root.0, &["status", "--json"]);
    assert!(initial.status.success());
    let value: serde_json::Value = serde_json::from_slice(&initial.stdout).unwrap();
    assert_eq!(value["state"], "locked");
    assert_eq!(value["queued"], 0);
    assert!(value["kind"].is_null());
    assert_eq!(value.as_object().unwrap().len(), 4);
    let mut watch = Running(
        command(&cli, &root.0)
            .args(["status", "--watch", "--json"])
            .spawn()
            .unwrap(),
    );
    let stdout = watch.0.stdout.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    let reader = thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if sender.send(line.unwrap()).is_err() {
                break;
            }
        }
    });
    let frame = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&frame).unwrap(),
        value
    );
    assert!(
        matches!(
            receiver.recv_timeout(Duration::from_millis(200)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ),
        "unchanged status repeated"
    );
    assert!(invoke(&cli, &root.0, &["config", "check"]).status.success());
    assert!(invoke(&cli, &root.0, &["reload"]).status.success());
    fs::write(&config, "[logging]\nlevel='invalid'\n").unwrap();
    assert!(!invoke(&cli, &root.0, &["config", "check"]).status.success());
    assert!(!invoke(&cli, &root.0, &["reload"]).status.success());
    assert!(
        invoke(&cli, &root.0, &["status", "--json"])
            .status
            .success()
    );
    fs::write(
        &config,
        "[logging]\nlevel='warn'\n[agent_sudo]\nuse_auth_cache=true\n",
    )
    .unwrap();
    assert!(invoke(&cli, &root.0, &["config", "check"]).status.success());
    assert!(invoke(&cli, &root.0, &["reload"]).status.success());
    drop(watch);
    reader.join().unwrap();
}
