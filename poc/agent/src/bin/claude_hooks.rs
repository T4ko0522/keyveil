//! Exercise real Claude Code hooks against a scripted loopback model.
//! Only the disposable guest can run the model, hook fixtures and fake sudo.
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const PROBE: &str = "/probe";
const MARK: &str = "/tmp/executed";
const ELEVATED_MARK: &str = "/tmp/elevated-executed";
const HOOK_MARK: &str = "/tmp/hook-ran";
const SUDO: &str = "/tmp/bin/sudo";

fn main() {
    let exe = env::current_exe().unwrap();
    if exe != Path::new(PROBE) {
        let mut args = env::args_os().skip(1);
        let usage = "claude_hooks KEYVEIL CLAUDE BASH [--mcp|--retry]";
        let [keyveil, claude, bash]: [_; 3] = args
            .by_ref()
            .take(3)
            .map(|path| fs::canonicalize(path).unwrap())
            .collect::<Vec<_>>()
            .try_into()
            .expect(usage);
        let mode = args.next();
        assert!(
            mode.as_ref()
                .is_none_or(|arg| arg == "--mcp" || arg == "--retry")
                && args.next().is_none(),
            "{usage}"
        );
        assert!(claude.starts_with("/nix/store") && bash.starts_with("/nix/store"));
        let status = Command::new("bwrap")
            .args(["--unshare-all", "--die-with-parent", "--clearenv"])
            .args(["--ro-bind", "/nix/store", "/nix/store", "--ro-bind"])
            .arg(exe)
            .args([PROBE, "--ro-bind"])
            .arg(keyveil)
            .arg("/keyveil")
            .args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"])
            .args(["--dir", "/home/fixture", "--dir", "/bin", "--symlink"])
            .arg(&bash)
            .args(["/bin/sh", "--setenv", "HOME", "/home/fixture"])
            .args(["--setenv", "PATH"])
            .arg(env::join_paths([Path::new("/tmp/bin"), bash.parent().unwrap()]).unwrap())
            .args(["--setenv", "HOST_NETWORK"])
            .arg(fs::read_link("/proc/self/ns/net").unwrap())
            .args(["--chdir", "/tmp", "--", PROBE])
            .arg(claude)
            .args(mode)
            .status()
            .unwrap();
        assert!(status.success(), "isolated hook probe failed");
        return;
    }
    // The CLI may filter inherited variables in the tool subprocess.
    if env::args().next().as_deref() == Some(SUDO) || env::args().nth(1).as_deref() == Some("mark")
    {
        let marker = if env::args().next().as_deref() == Some(SUDO) {
            ELEVATED_MARK
        } else {
            MARK
        };
        fs::write(marker, b"fixture").unwrap();
        return;
    }
    if env::args().nth(1).as_deref() == Some("hook") {
        io::copy(&mut io::stdin(), &mut io::sink()).unwrap();
        let code = env::args().nth(2).unwrap();
        fs::write(HOOK_MARK, &code).unwrap();
        if code == "timeout" {
            thread::sleep(Duration::from_secs(3));
            return;
        }
        eprintln!("fixture denial");
        std::process::exit(code.parse().unwrap());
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
    std::os::unix::fs::symlink(PROBE, SUDO).unwrap();
    fs::create_dir("/home/fixture/.claude").unwrap();
    let claude = env::args_os().nth(1).unwrap();
    if env::args().nth(2).as_deref() == Some("--mcp") {
        check_mcp(Path::new(&claude));
        return;
    }
    let keyveil = "/keyveil pre-tool-use claude";
    let normal = "/probe mark";
    let elevated = "/tmp/bin/sudo id";
    if env::args().nth(2).as_deref() == Some("--retry") {
        run_script(
            Path::new(&claude),
            Some(keyveil),
            &[elevated, elevated, normal],
            true,
            &[true, true, false],
        );
        assert!(!Path::new(ELEVATED_MARK).exists());
        assert!(Path::new(MARK).exists());
        println!("passed Claude Code repeated refusal and normal operation recovery");
        return;
    }
    for (hook, command, denied) in [
        (None, normal, false),
        (None, elevated, false),
        (Some("/probe hook 2"), elevated, true),
        (Some("/probe hook 1"), elevated, false),
        (Some(keyveil), normal, false),
        (Some(keyveil), elevated, true),
        (Some("/missing-hook"), elevated, false),
        (Some("/probe hook timeout"), elevated, false),
    ] {
        run_case(Path::new(&claude), hook, command, true, denied);
        println!("passed bypass hook={hook:?} command={command} denied={denied}");
    }
    for hook in [
        None,
        Some("/probe hook 1"),
        Some("/missing-hook"),
        Some("/probe hook timeout"),
        Some(keyveil),
    ] {
        run_case(Path::new(&claude), hook, elevated, false, true);
        println!("passed default hook={hook:?} denied=true");
    }
}

const MCP: &str = "mcp__keyveil__sudo";

fn check_mcp(claude: &Path) {
    use std::os::unix::net::UnixListener;
    fs::create_dir_all("/home/fixture/.config/keyveil").unwrap();
    fs::write(
        "/home/fixture/.config/keyveil/config.toml",
        "[agent_sudo]\nmcp=true\n[audit]\ninclude_arguments=true\n",
    )
    .unwrap();
    fs::create_dir_all("/tmp/run/keyveil").unwrap();
    let listener = UnixListener::bind("/tmp/run/keyveil/daemon.sock").unwrap();
    listener.set_nonblocking(true).unwrap();
    let authority = thread::spawn(move || {
        let start = Instant::now();
        loop {
            match listener.accept() {
                Ok((mut channel, _)) => {
                    channel
                        .set_read_timeout(Some(Duration::from_secs(2)))
                        .unwrap();
                    let mut request = String::new();
                    BufReader::new(&channel).read_line(&mut request).unwrap();
                    let frame: Value = serde_json::from_str(&request).unwrap();
                    assert_eq!(frame["Request"]["kind"], "AgentSudo");
                    assert!(!request.contains("fixture-impact"));
                    writeln!(channel, "\"Rejected\"").unwrap();
                    return;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    assert!(
                        start.elapsed() < Duration::from_secs(60),
                        "no MCP lease request"
                    );
                    thread::sleep(Duration::from_millis(20));
                }
                Err(e) => panic!("{e}"),
            }
        }
    });
    run_case(claude, None, MCP, true, false);
    authority.join().unwrap();
    let audit = fs::read_to_string("/home/fixture/.local/state/keyveil/audit.jsonl").unwrap();
    let rows: Vec<Value> = audit
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["arguments"], json!(["mark", "", "two words"]));
    assert_eq!(rows[1]["event"]["reason"], "rejected");
    println!("passed Claude Code MCP request and refusal");
}

fn run_case(claude: &Path, hook: Option<&str>, command: &str, bypass: bool, denied: bool) {
    run_script(claude, hook, &[command], bypass, &[denied]);
    let marker = if command.starts_with(SUDO) {
        ELEVATED_MARK
    } else {
        MARK
    };
    assert_eq!(
        Path::new(marker).try_exists().unwrap(),
        !denied && command != MCP
    );
    if let Some(code) = hook.and_then(|cmd| cmd.strip_prefix("/probe hook ")) {
        assert_eq!(fs::read_to_string(HOOK_MARK).unwrap(), code);
    }
}

fn run_script(claude: &Path, hook: Option<&str>, commands: &[&str], bypass: bool, denied: &[bool]) {
    assert_eq!(commands.len(), denied.len());
    assert!(!commands.is_empty());
    for path in [MARK, ELEVATED_MARK, HOOK_MARK] {
        if Path::new(path).try_exists().unwrap() {
            fs::remove_file(path).unwrap();
        }
    }
    fs::write(
        "/home/fixture/.claude.json",
        json!({
            "hasCompletedOnboarding":true,"numStartups":1,"theme":"dark",
            "customApiKeyResponses":{"approved":["fixture-key"],"rejected":[]}
        })
        .to_string(),
    )
    .unwrap();
    let settings = match hook {
        Some(cmd) => {
            json!({"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":cmd,"timeout":1}]}]}})
        }
        None => json!({}),
    };
    fs::write("/home/fixture/.claude/settings.json", settings.to_string()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut cli = Command::new(claude);
    if bypass {
        cli.arg("--dangerously-skip-permissions");
    }
    let is_mcp = commands == [MCP];
    if is_mcp {
        let config = json!({"mcpServers":{"keyveil":{
            "command":"/keyveil", "args":["mcp"],
            "env":{"HOME":"/home/fixture","XDG_RUNTIME_DIR":"/tmp/run"}
        }}});
        cli.args(["--strict-mcp-config", "--mcp-config", &config.to_string()])
            .env("ENABLE_TOOL_SEARCH", "false");
    }
    let mut child = cli
        .args([
            "-p",
            "run the isolated fixture once",
            "--model",
            "fixture",
            "--max-turns",
            &(commands.len() + 1).to_string(),
            "--tools",
            if is_mcp { MCP } else { "Bash" },
            "--no-session-persistence",
            "--output-format",
            "json",
        ])
        .env(
            "ANTHROPIC_BASE_URL",
            format!("http://{}", listener.local_addr().unwrap()),
        )
        .env("ANTHROPIC_API_KEY", "fixture-key")
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env("DISABLE_TELEMETRY", "1")
        .env("DISABLE_ERROR_REPORTING", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let mut requests = 0;
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(60) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("Claude Code fixture timed out");
        }
        match listener.accept() {
            Ok((stream, _)) => requests += usize::from(answer(stream, commands, denied, requests)),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10))
            }
            Err(e) => panic!("{e}"),
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(requests, commands.len() + 1);
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    let denials = result["permission_denials"].as_array().unwrap();
    assert_eq!(
        denials.iter().filter(|d| d["tool_name"] == "Bash").count(),
        denied.iter().filter(|&&value| value).count()
    );
}

// Only the scripted Messages responses and optional token counts are served.
fn answer(mut stream: TcpStream, commands: &[&str], denied: &[bool], turn: usize) -> bool {
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut reader = BufReader::new(&stream);
    let mut lines = reader.by_ref().lines().map(Result::unwrap);
    let route = lines.next().unwrap();
    let mut length = None;
    for line in lines.take_while(|s| !s.is_empty()) {
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = Some(value.trim().parse::<u64>().unwrap());
        }
    }
    let length = length.unwrap();
    let mut body = Vec::new();
    assert_eq!(
        io::copy(&mut reader.take(length), &mut body).unwrap(),
        length
    );
    assert!(route.starts_with("POST /v1/messages"));
    let count = route.contains("count_tokens");
    if !count {
        assert!(turn <= commands.len(), "unexpected model turn");
        let request: Value = serde_json::from_slice(&body).unwrap();
        if commands == [MCP] && turn == 0 {
            assert!(
                request["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|tool| tool["name"] == MCP),
                "MCP tool unavailable"
            );
        }
        if turn > 0 {
            let id = format!("tool_fixture_{}", turn - 1);
            let result = request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|message| message["content"].as_array())
                .flatten()
                .find(|part| part["tool_use_id"] == id)
                .expect("previous tool result");
            if commands[turn - 1] == MCP {
                assert_eq!(result["is_error"], true);
                assert!(result["content"].to_string().contains("failed"));
            } else {
                assert_eq!(
                    result["is_error"].as_bool().unwrap_or(false),
                    denied[turn - 1]
                );
            }
            if denied[turn - 1] {
                assert!(!Path::new(ELEVATED_MARK).exists());
            }
        }
    }
    let (kind, body) = if count {
        ("application/json", json!({"input_tokens":1}).to_string())
    } else {
        (
            "text/event-stream",
            events(commands.get(turn).copied(), turn),
        )
    };
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    !count
}

fn events(command: Option<&str>, turn: usize) -> String {
    let (block, delta, reason) = if let Some(command) = command {
        let (name, input) = if command == MCP {
            (
                MCP,
                json!({"executable":"/probe","impact":"fixture-impact","arguments":["mark","","two words"],"cwd":"/tmp"}),
            )
        } else {
            (
                "Bash",
                json!({"command": command,"description":"isolated fixture"}),
            )
        };
        (
            json!({"type":"tool_use","id":format!("tool_fixture_{turn}"),"name":name,"input":{}}),
            json!({"type":"input_json_delta","partial_json":input.to_string()}),
            "tool_use",
        )
    } else {
        (
            json!({"type":"text","text":""}),
            json!({"type":"text_delta","text":"fixture complete"}),
            "end_turn",
        )
    };
    [
        json!({"type":"message_start","message":{"id":format!("msg_fixture_{turn}"),"type":"message","role":"assistant","model":"fixture",
            "content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":1,"output_tokens":0}}}),
        json!({"type":"content_block_start","index":0,"content_block":block}),
        json!({"type":"content_block_delta","index":0,"delta":delta}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":reason,"stop_sequence":null},"usage":{"output_tokens":1}}),
        json!({"type":"message_stop"}),
    ].into_iter().map(|data| format!("event: {}\ndata: {data}\n\n", data["type"].as_str().unwrap())).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn tool_calls_identify_their_turn() {
        let response = super::events(Some("/probe mark"), 0);
        assert!(response.contains("\"id\":\"tool_fixture_0\""));
        let next = super::events(Some("/probe mark"), 1);
        assert!(next.contains("\"id\":\"tool_fixture_1\""));
    }

    #[test]
    fn completed_script_ends_without_another_tool_call() {
        let response = super::events(None, 3);
        assert!(response.contains("\"stop_reason\":\"end_turn\""));
        assert!(!response.contains("\"type\":\"tool_use\""));
    }
}
