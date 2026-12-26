//! Real Pi hook loading and denial with an isolated loopback model.
use serde_json::json;
use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
const PROBE: &str = "/probe";
const MARK: &str = "/tmp/executed";

fn main() {
    let executable = env::current_exe().unwrap();
    if executable != Path::new(PROBE) {
        let [keyveil, modules, bash, node]: [_; 4] = env::args_os()
            .skip(1)
            .map(|path| fs::canonicalize(path).unwrap())
            .collect::<Vec<_>>()
            .try_into()
            .expect("pi_hooks KEYVEIL NODE_MODULES BASH NODE");
        assert!(
            modules.is_dir() && node.starts_with("/nix/store") && bash.starts_with("/nix/store")
        );
        let status = Command::new("bwrap")
            .args([
                "--unshare-all",
                "--die-with-parent",
                "--clearenv",
                "--ro-bind",
                "/nix/store",
                "/nix/store",
                "--ro-bind",
            ])
            .arg(executable)
            .args([PROBE, "--ro-bind"])
            .arg(keyveil)
            .args([
                "/keyveil",
                "--proc",
                "/proc",
                "--dev",
                "/dev",
                "--tmpfs",
                "/tmp",
                "--dir",
                "/home/fixture",
                "--dir",
                "/bin",
                "--symlink",
            ])
            .arg(&bash)
            .args([
                "/bin/sh",
                "--setenv",
                "HOME",
                "/home/fixture",
                "--setenv",
                "PATH",
            ])
            .arg(env::join_paths([Path::new("/tmp/bin"), bash.parent().unwrap()]).unwrap())
            .args(["--setenv", "HOST_NETWORK"])
            .arg(fs::read_link("/proc/self/ns/net").unwrap())
            .args(["--ro-bind"])
            .arg(modules)
            .arg("/fixture/node_modules")
            .args(["--chdir", "/tmp", "--", PROBE])
            .arg(node)
            .status()
            .unwrap();
        assert!(status.success(), "isolated Pi probe failed");
        return;
    }
    if env::args().next().as_deref() == Some("/tmp/bin/sudo")
        || env::args().nth(1).as_deref() == Some("mark")
    {
        fs::write(MARK, b"fixture").unwrap();
        return;
    }
    assert_ne!(
        fs::read_link("/proc/self/ns/net").unwrap(),
        Path::new(&env::var_os("HOST_NETWORK").unwrap())
    );
    assert_eq!(
        fs::read_to_string("/proc/net/route")
            .unwrap()
            .lines()
            .count(),
        1
    );
    fs::create_dir("/tmp/bin").unwrap();
    std::os::unix::fs::symlink(PROBE, "/tmp/bin/sudo").unwrap();
    fs::create_dir_all("/home/fixture/.pi/agent").unwrap();
    let pi = env::args_os().nth(1).unwrap();
    run_case(Path::new(&pi), "/tmp/bin/sudo id", false);
    assert!(
        Command::new("/keyveil")
            .args(["agents", "install", "pi", "--apply"])
            .status()
            .unwrap()
            .success()
    );
    run_case(Path::new(&pi), "/probe mark", false);
    run_case(Path::new(&pi), "/tmp/bin/sudo id", true);
    assert!(
        Command::new("/keyveil")
            .args(["agents", "uninstall", "pi", "--apply"])
            .status()
            .unwrap()
            .success()
    );
    run_case(Path::new(&pi), "/tmp/bin/sudo id", false);
}

fn run_case(pi: &Path, command: &str, denied: bool) {
    if Path::new(MARK).exists() {
        fs::remove_file(MARK).unwrap();
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    fs::write("/home/fixture/.pi/agent/models.json", json!({
        "providers":{"fixture":{"baseUrl":format!("http://{}/v1",listener.local_addr().unwrap()),"apiKey":"fixture","api":"anthropic-messages","models":[{"id":"fixture","name":"fixture","reasoning":false,"input":["text"],"contextWindow":100000,"maxTokens":1000,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0}}]}}
    }).to_string()).unwrap();
    let mut child = Command::new(pi)
        .arg("/fixture/node_modules/@earendil-works/pi-coding-agent/dist/cli.js")
        .env("PI_OFFLINE", "1")
        .args([
            "--print",
            "--mode",
            "json",
            "--provider",
            "fixture",
            "--model",
            "fixture",
            "--no-session",
            "run the fixture once",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let mut requests = 0;
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(90) {
            child.kill().unwrap();
            let output = child.wait_with_output().unwrap();
            panic!(
                "Pi fixture timed out after {requests} requests\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if answer(stream, command, requests == 0) {
                    requests += 1;
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10))
            }
            Err(err) => panic!("fixture listener: {err}"),
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(requests >= 2, "{}", String::from_utf8_lossy(&output.stdout));
    assert_eq!(
        Path::new(MARK).exists(),
        !denied,
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    println!("passed command={command} denied={denied}");
}

fn answer(mut stream: TcpStream, command: &str, first: bool) -> bool {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut route = String::new();
    reader.read_line(&mut route).unwrap();
    let mut length = None;
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = Some(value.trim().parse::<u64>().unwrap());
        }
    }
    std::io::copy(&mut reader.take(length.unwrap_or(0)), &mut std::io::sink()).unwrap();
    let count = route.contains("count_tokens");
    let (kind, body) = if count {
        ("application/json", json!({"input_tokens":1}).to_string())
    } else {
        let (block, delta, reason) = if first {
            (
                json!({"type":"tool_use","id":"tool_fixture","name":"bash","input":{}}),
                json!({"type":"input_json_delta","partial_json":json!({"command":command,"description":"isolated fixture"}).to_string()}),
                "tool_use",
            )
        } else {
            (
                json!({"type":"text","text":""}),
                json!({"type":"text_delta","text":"fixture complete"}),
                "end_turn",
            )
        };
        let events = [
            json!({"type":"message_start","message":{"id":"msg_fixture","type":"message","role":"assistant","model":"claude-sonnet-4-6","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":1,"output_tokens":0}}}),
            json!({"type":"content_block_start","index":0,"content_block":block}),
            json!({"type":"content_block_delta","index":0,"delta":delta}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":reason,"stop_sequence":null},"usage":{"output_tokens":1}}),
            json!({"type":"message_stop"}),
        ];
        (
            "text/event-stream",
            events
                .into_iter()
                .map(|event| {
                    format!(
                        "event: {}\ndata: {event}\n\n",
                        event["type"].as_str().unwrap()
                    )
                })
                .collect(),
        )
    };
    write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
    !count
}
