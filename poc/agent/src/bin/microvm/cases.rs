//! Runs only after the parent has established the disposable guest session.
use super::{LIMIT, OBSERVE, Process, WORK, socket, status, wait_for};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const CLI: &str = "/run/current-system/sw/bin/keyveil";
const PAYLOAD: &str = "/run/current-system/sw/bin/keyveil-vm-probe";
const AUDIT: &str = "/home/fixture/.local/state/keyveil/audit.jsonl";
const CONFIG: &str = "/home/fixture/.config/keyveil/config.toml";
const LITERALS: [&str; 4] = ["", "a b", "c\nd", "\"quoted\""];

pub(super) fn run() {
    fs::create_dir_all(WORK).unwrap();
    let original = fs::read_to_string(CONFIG).unwrap();
    for cache in [false, true] {
        configure(&original, cache);
        for (suffix, mode, code) in [("ok", "ok", 0), ("fail", "fail", 7), ("quick", "quick", 0)] {
            let direct = format!("cli-{cache}-{suffix}");
            let before = auth_count();
            let status = direct_case(&direct, mode);
            assert_eq!(status.code(), Some(code), "CLI {direct} exit");
            assert_completed(
                &direct,
                cache,
                if code == 0 { "success" } else { "failed" },
                Some(code),
            );
            assert!(observation(&direct, "finished").is_file());
            let first_auth = auth_count();
            if !cache || suffix == "ok" {
                assert_eq!(first_auth, before + 1, "CLI {direct} authentication count");
            } else {
                assert_eq!(first_auth, before, "CLI cache was not reused");
            }
            let remote = format!("mcp-{cache}-{suffix}");
            let mut mcp = Mcp::start();
            mcp.call(&remote, mode);
            let result = mcp.read();
            assert_eq!(result["id"], remote);
            assert_eq!(
                result["result"]["structuredContent"]["outcome"],
                if code == 0 { "success" } else { "failed" }
            );
            assert_eq!(result["result"]["structuredContent"]["exitCode"], code);
            assert_completed(
                &remote,
                cache,
                if code == 0 { "success" } else { "failed" },
                Some(code),
            );
            assert!(observation(&remote, "finished").is_file());
            if cache {
                assert_eq!(auth_count(), first_auth, "MCP cache was not reused");
            } else {
                assert_eq!(auth_count(), first_auth + 1, "MCP authentication count");
            }
            // A completed ID cannot cause another execution on this connection.
            let received = history(&remote).len();
            mcp.call(&remote, mode);
            assert_eq!(mcp.read()["error"]["code"], -32600);
            mcp.close();
            assert_eq!(history(&remote).len(), received);
            clean();
            println!(
                "KEYVEIL_VM cli_mcp cache={cache} mode={mode} literal_request=true result=true duplicate_rejected=true"
            );
        }
    }
    configure(&original, true);
    for after_start in [false, true] {
        for explicit in [false, true] {
            let id = format!("withdraw-{after_start}-{explicit}");
            let auth = auth_count();
            let mut mcp = Mcp::start();
            mcp.call(&id, "wait");
            let pid = if after_start {
                Some(wait_pid(&observation(&id, "started")))
            } else {
                wait_for(&id, || {
                    !history(&id).is_empty() && status()["state"] == "active"
                });
                assert!(!observation(&id, "started").exists());
                None
            };
            let stopped = pid.map(|pid| {
                let started = Instant::now();
                thread::spawn(move || {
                    while running(pid) {
                        assert!(started.elapsed() < LIMIT, "cancelled payload still running");
                        thread::sleep(Duration::from_millis(5));
                    }
                    started.elapsed()
                })
            });
            if explicit {
                mcp.cancel(&id);
            } else {
                mcp.close();
            }
            wait_for(&id, || {
                history(&id)
                    .iter()
                    .any(|row| row["event"]["stage"] == "finished")
            });
            assert_completed(&id, true, "cancelled", None);
            assert!(
                !observation(&id, "finished").exists(),
                "cancelled payload completed"
            );
            if let Some(pid) = pid {
                wait_for(&id, || !running(pid));
            } else {
                assert!(
                    !observation(&id, "started").exists(),
                    "withdrawn request launched"
                );
                assert_eq!(auth_count(), auth, "withdrawn request authenticated");
            }
            if let Some(stopped) = stopped {
                let elapsed = stopped.join().unwrap();
                println!(
                    "KEYVEIL_VM payload_stop explicit={explicit} elapsed_ms={}",
                    elapsed.as_millis()
                );
                assert!(
                    elapsed < Duration::from_secs(2),
                    "normal stop waited for SIGKILL"
                );
            }
            clean();
            if explicit {
                mcp.assert_connected();
                mcp.close();
            }
            println!(
                "KEYVEIL_VM withdrawal after_start={after_start} explicit={explicit} cancelled=true stopped=true"
            );
        }
    }
    cancel_during_authentication(&original);
    selection_delays_sudo(&original);
}

fn selection_delays_sudo(original: &str) {
    use wayland_client::protocol::wl_pointer::ButtonState;

    configure(original, true);
    let id = "selection-holds-sudo";
    let before = auth_count();
    let display = PathBuf::from(std::env::var_os("WAYLAND_DISPLAY").unwrap());
    let (connection, pointer) = super::virtual_pointer::pointer(&display);
    let mut child = Process(
        command()
            .args(["sudo", "--impact", id, "--", PAYLOAD])
            .args(arguments(id, "ok"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    wait_for("selection request", || {
        !history(id).is_empty() && status()["state"] == "active"
    });
    thread::sleep(Duration::from_millis(800));
    let started = Instant::now();
    let now = || started.elapsed().as_millis() as u32;
    let step = || {
        pointer.frame();
        connection.roundtrip().unwrap();
        thread::sleep(Duration::from_millis(45));
    };
    pointer.motion_absolute(now(), 360, 56, 1280, 720);
    step();
    pointer.button(now(), 272, ButtonState::Pressed);
    step();
    pointer.motion_absolute(now(), 420, 56, 1280, 720);
    step();
    pointer.button(now(), 272, ButtonState::Released);
    step();
    wait_for("selected text", || {
        Command::new("wl-paste")
            .args(["--primary", "--no-newline"])
            .output()
            .is_ok_and(|out| out.status.success() && !out.stdout.is_empty())
    });
    thread::sleep(Duration::from_secs(4));
    assert!(
        !observation(id, "started").exists(),
        "sudo started during selection"
    );
    assert_eq!(auth_count(), before, "PAM started during selection");
    assert_eq!(history(id).len(), 1, "request ended during selection");
    pointer.motion_absolute(now(), 360, 56, 1280, 720);
    step();
    pointer.button(now(), 272, ButtonState::Pressed);
    step();
    pointer.button(now(), 272, ButtonState::Released);
    step();
    assert_eq!(child.wait("selection released").code(), Some(0));
    assert_completed(id, true, "success", Some(0));
    assert!(auth_count() - before <= 1, "unexpected PAM count");
    assert!(observation(id, "finished").exists());
    clean();
    println!("KEYVEIL_VM_SELECTION_SUCCESS");
}

fn cancel_during_authentication(original: &str) {
    configure(original, false);
    let id = "withdraw-pending-auth";
    let pending = Path::new(OBSERVE).join("auth-pending");
    assert!(!pending.exists(), "stale pending authentication");
    let hold = Path::new(WORK).join("hold-auth");
    fs::File::create_new(&hold).unwrap();
    let before = auth_count();
    let mut mcp = Mcp::start();
    mcp.call(id, "wait");
    let pid = wait_pid(&pending);
    let membership = fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap();
    let unit = membership.trim().strip_prefix("0::/").unwrap();
    assert!(unit.contains("/keyveil-sudo-") && unit.ends_with(".service"));
    let group = Path::new("/sys/fs/cgroup").join(unit).join("cgroup.events");
    assert!(!observation(id, "started").exists());
    mcp.cancel(id);
    wait_for(id, || {
        history(id)
            .iter()
            .any(|row| row["event"]["stage"] == "finished")
    });
    let alive = running(pid);
    println!("KEYVEIL_VM pending_before_release pam_alive={alive}");
    assert!(
        !alive,
        "cancelled PAM process still running before authentication release"
    );
    assert_completed(id, false, "cancelled", None);
    println!("KEYVEIL_VM pending outcome=cancelled pam_alive={alive}");
    assert_eq!(auth_count(), before);
    wait_for("pending authentication stopped", || {
        !Path::new(&format!("/proc/{pid}")).exists()
    });
    wait_for(
        "authentication service empty",
        || match fs::read_to_string(&group) {
            Ok(events) => events.lines().any(|line| line == "populated 0"),
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
        },
    );
    assert_eq!(auth_count(), before);
    assert!(!observation(id, "started").exists());
    assert!(!observation(id, "finished").exists());
    clean();
    mcp.assert_connected();
    mcp.close();
    fs::remove_file(hold).unwrap();
    let recovered = "after-auth-cancel-ok";
    assert_eq!(direct_case(recovered, "ok").code(), Some(0));
    assert_completed(recovered, false, "success", Some(0));
    assert!(observation(recovered, "finished").is_file());
    clean();
    println!(
        "KEYVEIL_VM authentication_pending stopped=true payload_started=false next_request=true"
    );
}

fn command() -> Command {
    let mut command = Command::new(CLI);
    command.current_dir(WORK);
    command
}

fn arguments(id: &str, mode: &str) -> Vec<String> {
    ["payload", id, mode]
        .into_iter()
        .chain(LITERALS)
        .map(str::to_owned)
        .collect()
}

fn configure(original: &str, cache: bool) {
    fs::write(CONFIG, with_policy(original, cache)).unwrap();
    let mut reload = Process(
        command()
            .arg("reload")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    assert!(reload.wait("configuration reload").success());
    clean();
}

fn with_policy(original: &str, cache: bool) -> String {
    let mut skipping = false;
    let mut text = String::new();
    for line in original.lines() {
        let trim = line.trim();
        if trim.starts_with('[') {
            skipping = trim == "[agent_sudo]";
        }
        if !skipping {
            text.push_str(line);
            text.push('\n');
        }
    }
    text.push_str(&format!(
        "\n[agent_sudo]\nmcp = true\nuse_auth_cache = {cache}\n"
    ));
    text
}

fn direct_case(id: &str, mode: &str) -> ExitStatus {
    clean();
    let mut child = Process(
        command()
            .args(["sudo", "--impact", id, "--", PAYLOAD])
            .args(arguments(id, mode))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    child.wait(id)
}

struct Mcp {
    process: Process,
    output: mpsc::Receiver<Value>,
}
impl Mcp {
    fn start() -> Self {
        clean();
        let mut child = command()
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, output) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let value = serde_json::from_str(&line.unwrap()).unwrap();
                if tx.send(value).is_err() {
                    break;
                }
            }
        });
        let mut mcp = Self {
            process: Process(child),
            output,
        };
        mcp.send(json!({"id":"initialize","method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"microvm-fixture","version":"1"}}}));
        assert_eq!(mcp.read()["result"]["protocolVersion"], "2025-06-18");
        mcp.send(json!({"method":"notifications/initialized"}));
        mcp
    }
    fn send(&mut self, mut value: Value) {
        value["jsonrpc"] = "2.0".into();
        writeln!(self.process.0.stdin.as_mut().unwrap(), "{value}").unwrap();
    }
    fn call(&mut self, id: &str, mode: &str) {
        self.send(json!({"id":id,"method":"tools/call","params":{"name":"sudo","arguments":{"impact":id,"executable":PAYLOAD,"arguments":arguments(id,mode),"cwd":WORK}}}));
    }
    fn read(&self) -> Value {
        self.output
            .recv_timeout(LIMIT)
            .expect("MCP response timed out")
    }
    fn cancel(&mut self, id: &str) {
        self.send(json!({"method":"notifications/cancelled","params":{"requestId":id}}));
        self.send(json!({"id":"cancel-ping","method":"ping"}));
        assert_eq!(self.read()["id"], "cancel-ping");
    }
    fn assert_connected(&mut self) {
        assert!(self.process.0.stdin.is_some());
        assert!(self.process.0.try_wait().unwrap().is_none());
        self.send(json!({"id":"after-cancel-ping","method":"ping"}));
        assert_eq!(self.read()["id"], "after-cancel-ping");
    }
    fn close(&mut self) {
        drop(self.process.0.stdin.take());
        assert!(self.process.wait("MCP shutdown").success());
    }
}

fn history(id: &str) -> Vec<Value> {
    fs::read_to_string(AUDIT)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|row| row["impact"] == id)
        .collect()
}

fn assert_completed(id: &str, cache: bool, result: &str, code: Option<i32>) {
    let rows = history(id);
    assert_eq!(rows.len(), 2, "audit pair for {id}");
    assert_eq!(rows[0]["id"], rows[1]["id"]);
    for row in &rows {
        assert_eq!(row["executable"], PAYLOAD);
        assert_eq!(row["cwd"], WORK);
        assert_eq!(row["use_auth_cache"], cache);
        let mode = if id.starts_with("withdraw-") {
            "wait"
        } else if id.ends_with("-fail") {
            "fail"
        } else if id.ends_with("-quick") {
            "quick"
        } else {
            "ok"
        };
        assert_eq!(row["arguments"], json!(arguments(id, mode)));
    }
    assert_eq!(rows[0]["event"]["stage"], "received");
    assert_eq!(rows[1]["event"]["result"], result, "audit result for {id}");
    assert_eq!(rows[1]["event"]["exit_code"], json!(code));
    if result == "cancelled" {
        assert_eq!(rows[1]["event"]["reason"], "user");
    }
}

fn auth_count() -> usize {
    fs::read_to_string(Path::new(OBSERVE).join("auth"))
        .unwrap_or_default()
        .lines()
        .count()
}

fn observation(id: &str, suffix: &str) -> PathBuf {
    Path::new(OBSERVE).join(format!("{id}.{suffix}"))
}

fn running(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/status")).is_ok_and(|status| {
        !status
            .lines()
            .any(|line| line.starts_with("State:") && line.contains('Z'))
    })
}

fn parse_pid(text: &str) -> Option<u32> {
    text.strip_suffix('\n')?
        .parse()
        .ok()
        .filter(|pid| *pid != 0)
}

fn wait_pid(path: &Path) -> u32 {
    let mut pid = None;
    wait_for("PID observation", || {
        pid = fs::read_to_string(path)
            .ok()
            .and_then(|text| parse_pid(&text));
        pid.is_some()
    });
    pid.unwrap()
}

fn clean() {
    wait_for("daemon idle", || status()["state"] == "idle");
    let directory = socket().parent().unwrap().to_owned();
    assert!(
        !fs::read_dir(directory)
            .unwrap()
            .flatten()
            .any(|entry| entry.path().extension().is_some_and(|ext| ext == "permit")),
        "permit left after request"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_replaces_only_its_section() {
        let original = "[overlay]\noutput='HEADLESS-1'\n[agent_sudo]\nmcp=false\nuse_auth_cache=false\n[audit]\ninclude_arguments=true\n";
        let result = with_policy(original, true);
        assert_eq!(result.matches("[agent_sudo]").count(), 1);
        assert!(result.contains("[audit]\ninclude_arguments=true"));
        assert!(result.contains("output='HEADLESS-1'"));
        assert!(result.ends_with("mcp = true\nuse_auth_cache = true\n"));
    }

    #[test]
    fn literal_payload_preserves_empty_and_multiline_arguments() {
        assert_eq!(
            arguments("sample", "ok"),
            ["payload", "sample", "ok", "", "a b", "c\nd", "\"quoted\""]
        );
    }

    #[test]
    fn pid_observation_requires_a_complete_positive_line() {
        assert_eq!(parse_pid("123\n"), Some(123));
        for text in ["", "1", "0\n", " 123\n", "123\n456\n", "4294967296\n"] {
            assert_eq!(parse_pid(text), None);
        }
    }
}
