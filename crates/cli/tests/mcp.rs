//! Real stdio server and CLI, with a display authority that never grants a launch.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::{
        fd::OwnedFd,
        unix::{
            fs::{OpenOptionsExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const LIMIT: Duration = Duration::from_secs(8);
const ARGS: [&str; 5] = ["", "line\nbreak", "\"quoted\"", "$HOME", ""];

fn cli(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_keyveil"));
    command
        .env_clear()
        .env("HOME", home)
        .env("XDG_RUNTIME_DIR", home)
        .current_dir(home);
    command
}

fn direct_request(home: &Path) -> Command {
    let mut command = cli(home);
    command
        .args([
            "sudo",
            "--impact",
            "private-impact",
            "--",
            "/test-only/marker",
        ])
        .args(ARGS);
    command
}

fn daemon(home: &Path) -> UnixListener {
    fs::create_dir(home.join("keyveil")).unwrap();
    let listener = UnixListener::bind(home.join("keyveil/daemon.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}

struct Server {
    child: Child,
    output: mpsc::Receiver<Value>,
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    fn start(home: &Path, cache: bool) -> (Self, UnixListener) {
        fs::create_dir_all(home.join(".config/keyveil")).unwrap();
        fs::write(home.join(".config/keyveil/config.toml"), format!(
            "[agent_sudo]\nmcp=true\nuse_auth_cache={cache}\n[audit]\ninclude_arguments=true\ninclude_cwd=true\ninclude_impact=true\n"
        )).unwrap();
        let listener = daemon(home);
        let mut child = cli(home)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, output) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if tx
                    .send(serde_json::from_str(&line.unwrap()).unwrap())
                    .is_err()
                {
                    break;
                }
            }
        });
        let mut server = Self { child, output };
        server.send(json!({"id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"probe","version":"1"}}}));
        assert_eq!(server.read()["result"]["protocolVersion"], "2025-06-18");
        server.send(json!({"method":"notifications/initialized"}));
        (server, listener)
    }
    fn send(&mut self, mut msg: Value) {
        msg["jsonrpc"] = "2.0".into();
        writeln!(self.child.stdin.as_mut().unwrap(), "{msg}").unwrap();
    }
    fn read(&self) -> Value {
        self.output.recv_timeout(LIMIT).unwrap()
    }
    fn call(&mut self, cwd: &Path) {
        self.call_with_id("probe", cwd);
    }
    fn call_with_id(&mut self, id: &str, cwd: &Path) {
        self.send(json!({"id":id,"method":"tools/call","params":{"name":"sudo","arguments":{
            "impact":"private-impact","executable":"/test-only/marker","arguments":ARGS,"cwd":cwd
        }}}));
    }
    fn disconnect(&mut self) {
        drop(self.child.stdin.take());
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            assert!(start.elapsed() < LIMIT);
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn request(listener: &UnixListener) -> UnixStream {
    let start = Instant::now();
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && start.elapsed() < LIMIT => {
                thread::sleep(Duration::from_millis(10))
            }
            Err(e) => panic!("missing lease request: {e}"),
        }
    };
    stream.set_read_timeout(Some(LIMIT)).unwrap();
    let mut frame = String::new();
    BufReader::new(&stream).read_line(&mut frame).unwrap();
    let message: Value = serde_json::from_str(&frame).unwrap();
    assert_eq!(message["Request"]["kind"], "AgentSudo");
    assert_eq!(message["Request"].as_object().unwrap().len(), 3);
    assert!(!frame.contains("private-impact") && !frame.contains("marker"));
    stream
}

fn records(home: &Path) -> Vec<Value> {
    fs::read_to_string(home.join(".local/state/keyveil/audit.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn cli_and_mcp_preserve_the_same_literal_request_and_rejection() {
    for cache in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let (mut server, listener) = Server::start(&home, cache);
        let mut direct = direct_request(&home).spawn().unwrap();
        writeln!(request(&listener), "\"Rejected\"").unwrap();
        assert_eq!(direct.wait().unwrap().code(), Some(1));
        server.call(&home);
        writeln!(request(&listener), "\"Rejected\"").unwrap();
        let result = server.read();
        assert_eq!(
            result["result"]["structuredContent"],
            json!({"requestId":"probe","outcome":"failed","exitCode":null})
        );
        assert!(!result.to_string().contains("private-impact"));
        server.call(&home);
        assert_eq!(server.read()["error"]["code"], -32600);
        server.disconnect();
        let rows = records(&home);
        assert_eq!(rows.len(), 4);
        assert_ne!(rows[0]["id"], rows[2]["id"]);
        for [received, finished] in rows.as_chunks::<2>().0 {
            assert_eq!(received["id"], finished["id"]);
            assert_eq!(received["arguments"], json!(ARGS));
            assert_eq!(received["cwd"], json!(home));
            assert_eq!(received["impact"], "private-impact");
            assert_eq!(received["executable"], "/test-only/marker");
            assert_eq!(received["use_auth_cache"], cache);
            assert_eq!(finished["event"]["reason"], "rejected");
            assert_eq!(finished["event"]["result"], "failed");
        }
    }
}

#[test]
fn mcp_preserves_the_rejection_and_warns_when_the_final_record_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let (mut server, listener) = Server::start(&home, false);
    server.call(&home);
    let mut peer = request(&listener);
    let state = home.join(".local/state/keyveil");
    fs::set_permissions(&state, fs::Permissions::from_mode(0o755)).unwrap();
    writeln!(peer, "\"Rejected\"").unwrap();
    let response = server.read();
    let result = &response["result"];
    assert_eq!(
        result["structuredContent"],
        json!({
            "requestId":"probe", "outcome":"failed", "exitCode":null, "warning":"history-save-failed"
        })
    );
    assert_eq!(result["isError"], true);
    assert_eq!(
        result["content"][0]["text"],
        result["structuredContent"].to_string()
    );
    server.disconnect();
    let rows = records(&home);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["event"]["stage"], "received");
}

#[test]
fn cli_preserves_the_exit_status_and_warns_when_the_final_record_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let listener = daemon(&home);
    let direct = direct_request(&home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut peer = request(&listener);
    let state = home.join(".local/state/keyveil");
    fs::set_permissions(&state, fs::Permissions::from_mode(0o755)).unwrap();
    writeln!(peer, "\"Rejected\"").unwrap();
    let output = direct.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let warning = String::from_utf8(output.stderr).unwrap();
    assert!(warning.contains("Could not save history"), "{warning}");
    assert!(!warning.contains("private-impact"));
    assert_eq!(records(&home).len(), 1);
}

#[test]
fn an_unwritable_receipt_prevents_cli_and_mcp_from_requesting_a_lease() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let (mut server, listener) = Server::start(&home, false);
    let state = home.join(".local/state/keyveil");
    fs::create_dir_all(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o755)).unwrap();
    server.call(&home);
    let response = server.read();
    assert_eq!(response["result"]["isError"], true);
    assert_eq!(
        response["result"]["structuredContent"],
        json!({"requestId":"probe","outcome":"failed","exitCode":null,"warning":"history-save-failed"})
    );
    let direct = direct_request(&home).output().unwrap();
    assert_eq!(direct.status.code(), Some(2));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(!state.join("audit.jsonl").exists());
    server.disconnect();
}

#[test]
fn mcp_reports_a_receipt_lock_timeout_before_any_lease_request() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let (mut server, listener) = Server::start(&home, false);
    let state = home.join(".local/state/keyveil");
    fs::create_dir_all(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    let lock = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(state.join("audit.lock"))
        .unwrap();
    lock.lock().unwrap();
    let start = Instant::now();
    server.call(&home);
    let response = server.read();
    assert!(start.elapsed() >= Duration::from_secs(5));
    assert_eq!(
        response["result"]["structuredContent"],
        json!({"requestId":"probe","outcome":"failed","exitCode":null,"warning":"history-save-failed"})
    );
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(!state.join("audit.jsonl").exists());
    server.disconnect();
}

#[test]
fn a_worker_lost_without_a_result_remains_unknown() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let (mut server, listener) = Server::start(&home, false);
    server.call(&home);
    let _peer = request(&listener);
    let pid = server.child.id();
    let children = fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).unwrap();
    let worker: i32 = children.split_whitespace().next().unwrap().parse().unwrap();
    // Only terminate the private, unprivileged test worker. No launch was granted.
    rustix::process::kill_process(
        rustix::process::Pid::from_raw(worker).unwrap(),
        rustix::process::Signal::KILL,
    )
    .unwrap();
    let response = server.read();
    assert_eq!(
        response["result"]["structuredContent"],
        json!({"requestId":"probe","outcome":"unknown","exitCode":null})
    );
    server.disconnect();
}

#[test]
fn eof_delivers_every_accepted_ping_response() {
    for _ in 0..64 {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let (mut server, _listener) = Server::start(&home, false);
        for id in 2..6 {
            server.send(json!({"id":id,"method":"ping"}));
        }
        server.disconnect();
        for id in 2..6 {
            assert_eq!(server.read()["id"], id);
        }
    }
}

#[test]
fn stalled_stdout_does_not_delay_cancellation_or_eof_exit() {
    for explicit in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        fs::create_dir_all(home.join(".config/keyveil")).unwrap();
        fs::write(
            home.join(".config/keyveil/config.toml"),
            "[agent_sudo]\nmcp=true\n",
        )
        .unwrap();
        let listener = daemon(&home);
        let (_reader, mut writer) = UnixStream::pair().unwrap();
        writer.set_nonblocking(true).unwrap();
        loop {
            match writer.write(&[0; 4096]) {
                Ok(_) => (),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) => panic!("could not fill stdout: {error}"),
            }
        }
        writer.set_nonblocking(false).unwrap();
        let child = cli(&home)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(OwnedFd::from(writer))
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let (_tx, output) = mpsc::channel();
        let mut server = Server { child, output };
        server.send(json!({"id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{}}}));
        server.send(json!({"method":"notifications/initialized"}));
        server.call(&home);
        let mut peer = BufReader::new(request(&listener));
        let start = Instant::now();
        if explicit {
            server.send(json!({"method":"notifications/cancelled","params":{"requestId":"probe"}}));
        } else {
            drop(server.child.stdin.take());
        }
        loop {
            assert!(start.elapsed() < LIMIT);
            if let Err(error) = writeln!(peer.get_mut(), "\"Queued\"") {
                assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
                break;
            }
            let mut frame = String::new();
            if peer.read_line(&mut frame).unwrap() == 0 {
                break;
            }
            assert_eq!(frame.trim(), "\"Poll\"");
        }
        drop(server.child.stdin.take());
        while server.child.try_wait().unwrap().is_none() {
            assert!(start.elapsed() < LIMIT);
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(records(&home)[1]["event"]["result"], "cancelled");
    }
}

#[test]
fn disabled_server_and_worker_never_request_a_lease() {
    let tmp = tempfile::tempdir().unwrap();
    for verb in ["mcp", "mcp-sudo"] {
        let output = cli(tmp.path()).arg(verb).output().unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
    assert!(!tmp.path().join(".local/state/keyveil").exists());
}

#[test]
fn cancellation_and_eof_retract_a_queued_request() {
    for explicit in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let (mut server, listener) = Server::start(&home, false);
        server.call(&home);
        let mut peer = BufReader::new(request(&listener));
        if explicit {
            server.send(json!({"method":"notifications/cancelled","params":{"requestId":"probe"}}));
            server.send(json!({"id":2,"method":"ping"}));
            assert_eq!(server.read()["id"], 2);
        } else {
            drop(server.child.stdin.take());
        }
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < LIMIT);
            writeln!(peer.get_mut(), "\"Queued\"").unwrap();
            let mut frame = String::new();
            if peer.read_line(&mut frame).unwrap() == 0 {
                break;
            }
            assert_eq!(frame.trim(), "\"Poll\"");
        }
        server.disconnect();
        let rows = records(&home);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1]["event"]["result"], "cancelled");
        assert_eq!(rows[1]["event"]["reason"], "user");
    }
}

// Observe the worker's open descriptor so cancellation cannot race ahead of
// the contested record. The parent has only one direct child at a time.
fn waiting_worker(server: &Server, lock: &Path) -> u32 {
    let pid = server.child.id();
    let start = Instant::now();
    loop {
        let children = fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).unwrap();
        for child in children.split_whitespace() {
            let fds = fs::read_dir(format!("/proc/{child}/fd")).unwrap();
            if fds
                .flatten()
                .any(|fd| fs::read_link(fd.path()).as_deref().ok() == Some(lock))
            {
                return child.parse().unwrap();
            }
        }
        assert!(
            start.elapsed() < LIMIT,
            "worker did not open the audit lock"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn cancellation_and_eof_interrupt_both_history_lock_waits() {
    for finished in [false, true] {
        for cancel in [true, false] {
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path().canonicalize().unwrap();
            let (mut server, listener) = Server::start(&home, false);
            let state = home.join(".local/state/keyveil");
            fs::create_dir_all(&state).unwrap();
            fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
            let path = state.join("audit.lock");
            let lock = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .unwrap();
            if finished {
                server.call(&home);
                let mut peer = request(&listener);
                lock.lock().unwrap();
                writeln!(peer, "\"Rejected\"").unwrap();
            } else {
                lock.lock().unwrap();
                server.call(&home);
            }
            let pid = waiting_worker(&server, &path);
            let start = Instant::now();
            if cancel {
                server.send(
                    json!({"method":"notifications/cancelled","params":{"requestId":"probe"}}),
                );
            } else {
                drop(server.child.stdin.take());
            }
            while Path::new(&format!("/proc/{pid}")).exists() {
                assert!(
                    start.elapsed() < Duration::from_secs(2),
                    "worker stuck: finished={finished} cancel={cancel}"
                );
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            if finished {
                assert_eq!(records(&home).len(), 1);
            } else {
                assert!(!state.join("audit.jsonl").exists());
            }
            if cancel {
                drop(lock);
                server.call_with_id("next", &home);
                writeln!(request(&listener), "\"Rejected\"").unwrap();
                let response = server.read();
                assert_eq!(response["id"], "next");
                assert_eq!(response["result"]["structuredContent"]["outcome"], "failed");
            }
            server.disconnect();
        }
    }
}
