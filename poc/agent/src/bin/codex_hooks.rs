//! Real Codex against a loopback Responses fixture in an isolated namespace.
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::DirBuilderExt,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const PROBE: &str = "/probe";
const MARK: &str = "/tmp/executed";
const REQUEST: &str = "/keyveil sudo --impact test -- /bin/sh -c '/probe mark'";
const CONFIG: &str = "/home/fixture/.codex/config.toml";

fn main() {
    let executable = env::current_exe().unwrap();
    if executable != Path::new(PROBE) {
        let [keyveil, codex, bash]: [_; 3] = env::args_os()
            .skip(1)
            .map(|path| fs::canonicalize(path).unwrap())
            .collect::<Vec<_>>()
            .try_into()
            .expect("codex_hooks KEYVEIL CODEX BASH");
        assert!(codex.starts_with("/nix/store") && bash.starts_with("/nix/store"));
        let status = Command::new("bwrap")
            .args(["--unshare-all", "--die-with-parent", "--clearenv"])
            .args(["--ro-bind", "/nix/store", "/nix/store", "--ro-bind"])
            .arg(executable)
            .args([PROBE, "--ro-bind"])
            .arg(keyveil)
            .args([
                "/keyveil", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp",
            ])
            .args(["--dir", "/home/fixture", "--dir", "/bin", "--symlink"])
            .arg(&bash)
            .args(["/bin/sh", "--setenv", "HOME", "/home/fixture"])
            .args(["--setenv", "XDG_RUNTIME_DIR", "/tmp/runtime"])
            .args(["--setenv", "PATH"])
            .arg(env::join_paths([Path::new("/tmp/bin"), bash.parent().unwrap()]).unwrap())
            .args(["--setenv", "HOST_NETWORK"])
            .arg(fs::read_link("/proc/self/ns/net").unwrap())
            .args(["--chdir", "/tmp", "--", PROBE])
            .arg(codex)
            .status()
            .unwrap();
        assert!(status.success(), "isolated Codex probe failed");
        return;
    }
    if env::args().next().as_deref() == Some("/tmp/bin/sudo")
        || env::args().nth(1).as_deref() == Some("mark")
    {
        fs::write(MARK, b"fixture").unwrap();
        return;
    }
    if env::args().nth(1).as_deref() == Some("hook-error") {
        std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).unwrap();
        std::process::exit(1);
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
    fs::DirBuilder::new()
        .mode(0o700)
        .create("/tmp/runtime")
        .unwrap();
    std::os::unix::fs::symlink(PROBE, "/tmp/bin/sudo").unwrap();
    fs::create_dir("/home/fixture/.codex").unwrap();
    let codex = env::args_os().nth(1).unwrap();
    for (hook, command, denied) in [
        (None, "/probe mark", false),
        (None, "/tmp/bin/sudo id", false),
        (Some("/keyveil pre-tool-use codex"), "/probe mark", false),
        (
            Some("/keyveil pre-tool-use codex"),
            "/tmp/bin/sudo id",
            true,
        ),
        (Some("/missing-hook"), "/tmp/bin/sudo id", false),
        (Some("/probe hook-error"), "/tmp/bin/sudo id", false),
    ] {
        run_case(Path::new(&codex), hook, command, denied);
        println!("passed hook={hook:?} denied={denied}");
    }
    assert!(fs::read_dir("/tmp/runtime").unwrap().next().is_none());
    fs::create_dir_all("/home/fixture/.config/keyveil").unwrap();
    fs::write(
        "/home/fixture/.config/keyveil/config.toml",
        "[agent_sudo]\ncodex_tool_model = true\n",
    )
    .unwrap();
    run_case(
        Path::new(&codex),
        Some("/keyveil pre-tool-use codex"),
        REQUEST,
        true,
    );
    let audit = fs::read_to_string("/home/fixture/.local/state/keyveil/audit.jsonl").unwrap();
    let rows: Vec<Value> = audit
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["event"]["stage"], "received");
    assert_eq!(rows[1]["event"]["result"], "failed");
    for row in rows {
        let identity = &row["identity"];
        assert_eq!(identity["harness"]["value"], "codex");
        assert_eq!(identity["model"]["value"], "gpt-5.4");
        assert_eq!(identity["model"]["source"], "Inferred");
        assert_eq!(identity["model_origin"], "ToolCall");
    }
    println!("passed Codex model selection");
}

fn run_case(codex: &Path, hook: Option<&str>, command: &str, denied: bool) {
    if Path::new(MARK).exists() {
        fs::remove_file(MARK).unwrap();
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    fs::write(
        CONFIG,
        format!(
            "model = 'gpt-5.4'\nmodel_provider = 'fixture'\n[features]\nhooks = true\n[model_providers.fixture]\nname = 'fixture'\nbase_url = 'http://{}/v1'\nwire_api = 'responses'\nrequires_openai_auth = false\n",
            listener.local_addr().unwrap()
        ),
    )
    .unwrap();
    let settings = hook.map_or_else(
        || json!({}),
        |command| json!({"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":command,"timeout":3}]}]}}),
    );
    fs::write("/home/fixture/.codex/hooks.json", settings.to_string()).unwrap();
    let mut child = Command::new(codex)
        .args([
            "exec",
            "--dangerously-bypass-approvals-and-sandbox",
            "--dangerously-bypass-hook-trust",
            "--skip-git-repo-check",
            "--ephemeral",
            "--no-subagents",
            "--web-search",
            "disabled",
            "--json",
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
        if start.elapsed() > Duration::from_secs(30) {
            child.kill().unwrap();
            let output = child.wait_with_output().unwrap();
            panic!(
                "Codex fixture timed out after {requests} requests\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        match listener.accept() {
            Ok((stream, _)) => {
                requests += 1;
                answer(stream, command, requests == 1);
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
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
    assert_eq!(requests, 2, "{}", String::from_utf8_lossy(&output.stdout));
    assert_eq!(
        Path::new(MARK).exists(),
        !denied,
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

fn answer(mut stream: TcpStream, command: &str, first: bool) {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut route = String::new();
    reader.read_line(&mut route).unwrap();
    assert!(route.starts_with("POST /v1/responses"), "{route}");
    let mut length = None;
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = Some(value.trim().parse::<usize>().unwrap());
        }
    }
    let mut bytes = vec![0; length.unwrap()];
    reader.read_exact(&mut bytes).unwrap();
    let request: Value = serde_json::from_slice(&bytes).unwrap();
    if first && command == REQUEST {
        assert_eq!(request["model"], "gpt-5.4");
        // A lookup at sudo time must not mistake the new default for this call's model.
        let config = fs::read_to_string(CONFIG).unwrap();
        fs::write(CONFIG, config.replace("gpt-5.4", "gpt-5.5")).unwrap();
    }
    let tool = request["tools"].as_array().unwrap().iter().find(|tool| {
        matches!(
            tool["name"].as_str(),
            Some("exec_command" | "shell_command" | "shell")
        )
    });
    let mut messages = vec![
        json!({"type":"response.created","response":{"id":"resp_fixture","status":"in_progress","output":[]}}),
    ];
    let item = if first {
        let name = tool.expect("Codex shell tool")["name"].as_str().unwrap();
        let input = if name == "exec_command" {
            json!({"cmd":command, "yield_time_ms":1000})
        } else if name == "shell" {
            json!({"command":["/bin/sh","-c",command]})
        } else {
            json!({"command":command})
        };
        json!({"type":"function_call","id":"fc_fixture","call_id":"call_fixture","name":name,"arguments":input.to_string()})
    } else {
        json!({"type":"message","id":"msg_fixture","role":"assistant","status":"completed","content":[{"type":"output_text","text":"fixture complete","annotations":[]}]})
    };
    messages.push(json!({"type":"response.output_item.added","output_index":0,"item":item}));
    messages.push(json!({"type":"response.output_item.done","output_index":0,"item":item}));
    messages.push(json!({"type":"response.completed","response":{"id":"resp_fixture","status":"completed","output":[item],"usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2}}}));
    let body: String = messages
        .into_iter()
        .map(|event| {
            format!(
                "event: {}\ndata: {event}\n\n",
                event["type"].as_str().unwrap()
            )
        })
        .collect();
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
}
