//! Loopback observations in disposable bubblewrap namespaces with temporary keys,
//! a synthetic non-root account and empty HOME. This is not a sudo/PAM or VM test.
mod isolation;
use std::{
    fs,
    io::Read,
    net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[test]
#[ignore = "requires bubblewrap and Nix store OpenSSH/compiler tools"]
fn loopback_host_key_mismatch_never_executes() {
    if isolation::run("loopback_host_key_mismatch_never_executes") {
        return;
    }
    let fixture = Fixture::new();
    let marker = fixture.root.join("untrusted-execution");
    for (server, known) in [(0, "empty_hosts"), (1, "known_hosts")] {
        let result = fixture
            .ssh(server, known)
            .arg("127.0.0.1")
            .arg(fixture.payload(&marker, "once"))
            .output()
            .unwrap();
        assert!(!result.status.success());
        let diagnostic = String::from_utf8_lossy(&result.stderr);
        assert!(
            diagnostic.contains("Host key verification failed"),
            "{diagnostic}"
        );
        assert!(!marker.exists());
    }
    let result = fixture
        .ssh(0, "known_hosts")
        .arg("127.0.0.1")
        .arg(fixture.payload(&marker, "once"))
        .output()
        .unwrap();
    assert_success(result);
    assert_eq!(fs::read_to_string(marker).unwrap(), "started\nfinished\n");
    let denied_marker = fixture.root.join("authentication-denied");
    let denied = fixture
        .ssh(0, "known_hosts")
        .args(["-o", "PubkeyAuthentication=no", "127.0.0.1"])
        .arg(fixture.payload(&denied_marker, "once"))
        .output()
        .unwrap();
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("Permission denied"));
    assert!(!denied_marker.exists());
}

struct Server {
    port: u16,
    child: Child,
}
struct Fixture {
    root: PathBuf,
    servers: Vec<Server>,
    login: String,
}
impl Fixture {
    fn new() -> Self {
        isolation::require_guest();
        let login_output = Command::new("id").arg("-un").output().unwrap();
        assert!(login_output.status.success());
        let login = String::from_utf8(login_output.stdout)
            .unwrap()
            .trim()
            .to_owned();
        require_clean_account(&login)
            .expect("refusing SSH fixture: account startup configuration is not isolated");
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("keyveil-ssh-{}-{nonce}", std::process::id()));
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let mut fixture = Self {
            root,
            servers: vec![],
            login,
        };
        fixture.key("identity");
        fs::write(fixture.root.join("empty_hosts"), "").unwrap();
        fs::write(fixture.root.join("payload.rs"), include_str!("payload.rs")).unwrap();
        assert_success(
            Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
                .arg("--edition=2024")
                .arg(fixture.root.join("payload.rs"))
                .arg("-o")
                .arg(fixture.root.join("payload"))
                .output()
                .unwrap(),
        );
        for index in 0..2 {
            fixture.key(&format!("host{index}"));
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            drop(listener);
            let config = fixture.root.join(format!("sshd{index}.conf"));
            fs::write(&config, format!(
                "ListenAddress 127.0.0.1\nPort {port}\nHostKey {}\nAuthorizedKeysFile {}\nPidFile {}\nStrictModes no\nUsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nPubkeyAuthentication yes\nAuthenticationMethods publickey\nAllowUsers {}\nPermitUserRC no\nPermitUserEnvironment no\nPermitTTY no\nAllowTcpForwarding no\nAllowAgentForwarding no\nX11Forwarding no\nPermitTunnel no\nLogLevel ERROR\n",
                fixture.root.join(format!("host{index}")).display(),
                fixture.root.join("identity.pub").display(),
                fixture.root.join(format!("sshd{index}.pid")).display(), fixture.login
            )).unwrap();
            let sshd = executable("sshd");
            let child = Command::new(sshd)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("LANG", "C")
                .args(["-D", "-e", "-f"])
                .arg(config)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            fixture.servers.push(Server { port, child });
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if TcpStream::connect_timeout(
                    &SocketAddrV4::new(Ipv4Addr::LOCALHOST, port).into(),
                    Duration::from_millis(50),
                )
                .is_ok()
                {
                    break;
                }
                if let Some(status) = fixture.servers[index].child.try_wait().unwrap() {
                    let mut error = String::new();
                    fixture.servers[index]
                        .child
                        .stderr
                        .take()
                        .unwrap()
                        .read_to_string(&mut error)
                        .unwrap();
                    panic!("temporary sshd failed ({status}): {error}");
                }
                assert!(
                    Instant::now() < deadline,
                    "temporary sshd readiness timed out"
                );
                thread::sleep(Duration::from_millis(10));
            }
        }
        // Both endpoints intentionally use the first server's identity. Server two must reject it.
        let public = fs::read_to_string(fixture.root.join("host0.pub")).unwrap();
        fs::write(
            fixture.root.join("known_hosts"),
            fixture
                .servers
                .iter()
                .map(|server| format!("[127.0.0.1]:{} {public}", server.port))
                .collect::<String>(),
        )
        .unwrap();
        let public = fs::read_to_string(fixture.root.join("host1.pub")).unwrap();
        fs::write(
            fixture.root.join("second_hosts"),
            format!("[127.0.0.1]:{} {public}", fixture.servers[1].port),
        )
        .unwrap();
        fixture
    }
    fn key(&self, name: &str) {
        assert_success(
            Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f"])
                .arg(self.root.join(name))
                .output()
                .unwrap(),
        );
    }
    fn ssh(&self, server: usize, known: &str) -> Command {
        // Keep the synthetic account free of shell/sshd startup hooks.
        require_clean_account(&self.login)
            .expect("refusing SSH connection: startup configuration changed");
        let mut ssh = Command::new(executable("ssh"));
        ssh.env_clear().env("LANG", "C");
        ssh.args([
            "-F",
            "/dev/null",
            "-o",
            "BatchMode=yes",
            "-o",
            "IdentitiesOnly=yes",
            "-o",
            "IdentityAgent=none",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "GlobalKnownHostsFile=/dev/null",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ConnectionAttempts=1",
            "-o",
            "LogLevel=ERROR",
            "-o",
            "ClearAllForwardings=yes",
        ])
        .arg("-o")
        .arg(format!(
            "UserKnownHostsFile={}",
            self.root.join(known).display()
        ))
        .arg("-i")
        .arg(self.root.join("identity"))
        .arg("-p")
        .arg(self.servers[server].port.to_string())
        .arg("-l")
        .arg(&self.login);
        ssh
    }
    fn payload(&self, marker: &Path, mode: &str) -> String {
        [
            self.root.join("payload").to_str().unwrap(),
            marker.to_str().unwrap(),
            mode,
        ]
        .map(quote)
        .join(" ")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        for server in &mut self.servers {
            let _ = server.child.kill();
            let _ = server.child.wait();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn executable(name: &str) -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|directory| directory.join(name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| panic!("missing {name}"))
}
fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
fn assert_success(output: Output) {
    assert!(
        output.status.success(),
        "command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "requires bubblewrap and Nix store OpenSSH/compiler tools"]
fn verified_connections_cannot_reuse_approval_or_replay_after_disconnect() {
    if isolation::run("verified_connections_cannot_reuse_approval_or_replay_after_disconnect") {
        return;
    }
    use super::{Auth, Gate, Phase};
    let fixture = Fixture::new();
    let mut first = Session::connect(&fixture, 0, 1);
    let second = Session::connect(&fixture, 1, 2);
    let marker = fixture.root.join("approved-execution");
    let shown = first.display(&marker, "once");

    let mut wrong_host = Gate::new(shown.clone());
    wrong_host.approve(&shown, true);
    assert!(second.launch(&mut wrong_host, Auth::Cached).is_none());
    assert!(!marker.exists());

    let mut denied = Gate::new(shown.clone());
    denied.approve(&shown, false);
    assert!(first.launch(&mut denied, Auth::Cached).is_none());
    assert!(!marker.exists());

    let mut cancelled = Gate::new(shown.clone());
    cancelled.approve(&shown, true);
    cancelled.withdraw(false);
    assert!(first.launch(&mut cancelled, Auth::Cached).is_none());
    assert!(!marker.exists());

    let mut accepted = Gate::new(shown.clone());
    accepted.approve(&shown, true);
    assert_success(
        first
            .launch(&mut accepted, Auth::Cached)
            .unwrap()
            .wait_with_output()
            .unwrap(),
    );
    assert!(first.launch(&mut accepted, Auth::Cached).is_none());
    assert_eq!(fs::read_to_string(&marker).unwrap(), "started\nfinished\n");
    assert_eq!(
        fs::read_to_string(marker.with_extension("cwd")).unwrap(),
        shown.cwd
    );

    let pending_marker = fixture.root.join("pending-disconnect");
    let pending = first.display(&pending_marker, "once");
    let mut pending_gate = Gate::new(pending.clone());
    pending_gate.approve(&pending, true);
    first.disconnect();
    assert!(first.launch(&mut pending_gate, Auth::Cached).is_none());
    assert_eq!(pending_gate.phase, Phase::Cancelled);
    assert!(!pending_marker.exists());

    let mut reconnected = Session::connect(&fixture, 0, 3);
    assert!(
        reconnected
            .launch(&mut pending_gate, Auth::Cached)
            .is_none()
    );
    let mut replay = Gate::new(shown.clone());
    replay.approve(&shown, true);
    assert!(reconnected.launch(&mut replay, Auth::Cached).is_none());
    assert_eq!(fs::read_to_string(&marker).unwrap(), "started\nfinished\n");

    let running_marker = fixture.root.join("running-disconnect");
    let running = reconnected.display(&running_marker, "wait");
    let mut running_gate = Gate::new(running.clone());
    running_gate.approve(&running, true);
    let child = reconnected
        .launch(&mut running_gate, Auth::Reauthenticated)
        .unwrap();
    wait_for(|| {
        fs::read_to_string(&running_marker).is_ok_and(|content| content.contains("started"))
    });
    reconnected.disconnect();
    running_gate.withdraw(false);
    assert_eq!(running_gate.phase, Phase::Unknown);
    let _ = child.wait_with_output().unwrap();
    let final_connection = Session::connect(&fixture, 0, 4);
    assert!(
        final_connection
            .launch(&mut running_gate, Auth::Cached)
            .is_none()
    );
    // The payload has a two-second maximum lifetime even if remote termination is unobservable.
    thread::sleep(Duration::from_millis(2100));
    assert_eq!(
        fs::read_to_string(&running_marker)
            .unwrap()
            .matches("started")
            .count(),
        1
    );

    let cancel_marker = fixture.root.join("running-cancel");
    let cancel = final_connection.display(&cancel_marker, "wait");
    let mut cancel_gate = Gate::new(cancel.clone());
    cancel_gate.approve(&cancel, true);
    let mut child = final_connection
        .launch(&mut cancel_gate, Auth::Cached)
        .unwrap();
    wait_for(|| {
        fs::read_to_string(&cancel_marker).is_ok_and(|content| content.contains("started"))
    });
    child.kill().unwrap();
    let _ = child.wait_with_output().unwrap();
    cancel_gate.withdraw(false);
    assert_eq!(cancel_gate.phase, Phase::Unknown);
    assert!(
        final_connection
            .launch(&mut cancel_gate, Auth::Cached)
            .is_none()
    );
    thread::sleep(Duration::from_millis(2100));
    assert_eq!(
        fs::read_to_string(&cancel_marker)
            .unwrap()
            .matches("started")
            .count(),
        1
    );
}

struct Session<'a> {
    fixture: &'a Fixture,
    server: usize,
    generation: u64,
    socket: PathBuf,
    master: Child,
}
impl<'a> Session<'a> {
    fn connect(fixture: &'a Fixture, server: usize, generation: u64) -> Self {
        let socket = fixture.root.join(format!("control{generation}"));
        let known = if server == 0 {
            "known_hosts"
        } else {
            "second_hosts"
        };
        let master = fixture
            .ssh(server, known)
            .args(["-M", "-N", "-S"])
            .arg(&socket)
            .arg("127.0.0.1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let session = Self {
            fixture,
            server,
            generation,
            socket,
            master,
        };
        wait_for(|| session.alive());
        session
    }
    fn command(&self) -> Command {
        let mut command = self.fixture.ssh(self.server, "empty_hosts");
        // Never fall back to an unapproved new connection if the control socket disappears.
        command
            .arg("-S")
            .arg(&self.socket)
            .args(["-o", "ProxyCommand=/bin/false"]);
        command
    }
    fn alive(&self) -> bool {
        self.command()
            .args(["-O", "check", "127.0.0.1"])
            .output()
            .unwrap()
            .status
            .success()
    }
    fn display(&self, marker: &Path, mode: &str) -> super::Displayed {
        let mut shown = super::example();
        shown.session = self.generation;
        shown.host = format!("127.0.0.1:{}", self.fixture.servers[self.server].port);
        shown.host_key =
            fs::read_to_string(self.fixture.root.join(format!("host{}.pub", self.server))).unwrap();
        shown.login = self.fixture.login.clone();
        shown.run_as = self.fixture.login.clone();
        shown.command = self.fixture.root.join("payload").to_str().unwrap().into();
        shown.cwd = self.fixture.root.to_str().unwrap().into();
        shown.args = vec![
            marker.to_str().unwrap().into(),
            mode.into(),
            shown.cwd.clone(),
        ];
        shown
    }
    fn launch(&self, gate: &mut super::Gate, auth: super::Auth) -> Option<Child> {
        if !self.alive() {
            gate.withdraw(false);
            return None;
        }
        let mut current = gate.shown.clone();
        let identity = self.display(Path::new("unused"), "once");
        current.session = identity.session;
        current.host = identity.host;
        current.host_key = identity.host_key;
        current.login = identity.login;
        current.run_as = identity.run_as;
        if !gate.start(&current, auth) {
            return None;
        }
        let remote = std::iter::once(current.command.as_str())
            .chain(current.args.iter().map(String::as_str))
            .map(quote)
            .collect::<Vec<_>>()
            .join(" ");
        Some(
            self.command()
                .arg("127.0.0.1")
                .arg(remote)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        )
    }
    fn disconnect(&mut self) {
        let _ = self.master.kill();
        let _ = self.master.wait();
    }
}
impl Drop for Session<'_> {
    fn drop(&mut self) {
        self.disconnect();
    }
}
fn wait_for(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !predicate() {
        assert!(Instant::now() < deadline, "SSH observation timed out");
        thread::sleep(Duration::from_millis(20));
    }
}

// sshd still invokes the account's configured shell and can execute system sshrc.
// Keep a defensive check on the synthetic account in addition to namespace isolation.
fn require_clean_account(login: &str) -> Result<(), String> {
    let output = Command::new("getent")
        .args(["passwd", login])
        .output()
        .map_err(|_| "getent unavailable")?;
    if !output.status.success() {
        return Err("account lookup failed".into());
    }
    let entry = String::from_utf8(output.stdout).map_err(|_| "invalid account record")?;
    let fields: Vec<_> = entry.trim_end().split(':').collect();
    if fields.len() != 7 {
        return Err("invalid account record".into());
    }
    let paths = startup_paths(Path::new(fields[6]), Path::new(fields[5]))?;
    reject_startup_files(&paths)
}
fn startup_paths(shell: &Path, home: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths = vec![PathBuf::from("/etc/ssh/sshrc")];
    match shell.file_name().and_then(|value| value.to_str()) {
        Some("sh" | "dash") => {}
        Some("bash") => paths.extend([
            PathBuf::from("/etc/bashrc"),
            PathBuf::from("/etc/bash.bashrc"),
            home.join(".bashrc"),
        ]),
        Some("zsh") => paths.extend([
            PathBuf::from("/etc/zshenv"),
            PathBuf::from("/etc/zsh/zshenv"),
            home.join(".zshenv"),
        ]),
        _ => return Err("unsupported account shell; use a disposable account".into()),
    }
    Ok(paths)
}
fn reject_startup_files(paths: &[PathBuf]) -> Result<(), String> {
    for path in paths {
        match fs::symlink_metadata(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => {
                return Err(
                    "startup file exists or cannot be inspected; use a disposable account".into(),
                );
            }
        }
    }
    Ok(())
}
#[test]
fn startup_preflight_rejects_existing_files_and_unknown_shells() {
    assert!(reject_startup_files(&[std::env::current_exe().unwrap()]).is_err());
    assert!(startup_paths(Path::new("/bin/fish"), Path::new("/unused")).is_err());
    let zsh = startup_paths(Path::new("/bin/zsh"), Path::new("/account")).unwrap();
    assert!(zsh.contains(&PathBuf::from("/etc/zshenv")));
    assert!(zsh.contains(&PathBuf::from("/account/.zshenv")));
    let bash = startup_paths(Path::new("/bin/bash"), Path::new("/account")).unwrap();
    assert!(bash.contains(&PathBuf::from("/account/.bashrc")));
}
