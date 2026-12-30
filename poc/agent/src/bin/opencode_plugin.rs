//! Isolated OpenCode plugin probe. No privileged command or real model is called.
use std::os::unix::process::CommandExt;
use std::{
    env, fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
unsafe extern "C" {
    fn socket(domain: i32, kind: i32, protocol: i32) -> i32;
    fn ioctl(fd: i32, request: u64, ...) -> i32;
    fn close(fd: i32) -> i32;
    fn kill(pid: i32, signal: i32) -> i32;
}
fn loopback() {
    #[repr(C)]
    struct Ifreq {
        name: [u8; 16],
        flags: i16,
        padding: [u8; 22],
    }
    let mut req = Ifreq {
        name: [0; 16],
        flags: 0,
        padding: [0; 22],
    };
    req.name[..2].copy_from_slice(b"lo");
    unsafe {
        let fd = socket(2, 2, 0);
        assert!(fd >= 0);
        assert_eq!(ioctl(fd, 0x8913, &mut req), 0);
        req.flags |= 1 | 64;
        assert_eq!(ioctl(fd, 0x8914, &req), 0);
        close(fd);
    }
}
fn probe(path: &Path) {
    if env::args().nth(3).as_deref() == Some("--deepseek") {
        let invocation = keyveil_agent::Invocation::parse(
            &["--impact", "identity probe", "--", "/bin/true"].map(String::from),
            env::current_dir().unwrap(),
        )
        .unwrap();
        let id = keyveil_agent::identify_current(&invocation, &Default::default());
        assert_eq!(id.harness.value.as_deref(), Some("opencode"));
        assert_eq!(id.model.value.as_deref(), Some("deepseek-v4-flash"));
        assert_eq!(id.provider.source, keyveil_agent::Source::Unknown);
        assert_eq!(
            env::var("KEYVEIL_OPENCODE_PROVIDER").as_deref(),
            Ok("deepseek")
        );
        assert_eq!(
            env::var("KEYVEIL_OPENCODE_SESSION").unwrap(),
            env::var("OPENCODE_SESSION_ID").unwrap()
        );
        fs::write(path, "deepseek model verified; local endpoint unknown").unwrap();
        return;
    }
    let parallel = env::args().any(|arg| arg == "--parallel");
    let names = [
        "HOME",
        "XDG_CONFIG_HOME",
        "OPENCODE_SESSION_ID",
        "KEYVEIL_OPENCODE_SESSION",
        "KEYVEIL_OPENCODE_CALL",
        "KEYVEIL_OPENCODE_PROVIDER",
        "KEYVEIL_OPENCODE_MODEL",
    ];
    let values: Vec<_> = names
        .iter()
        .filter_map(|key| env::var(key).ok().map(|value| (*key, value)))
        .collect();
    let full: Vec<_> = values
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    let plain: Vec<_> = full
        .iter()
        .copied()
        .filter(|(key, _)| !key.starts_with("KEYVEIL_"))
        .collect();
    let inv = keyveil_agent::Invocation::parse(
        &["--impact", "anthropic", "--", "/unused"].map(String::from),
        env::current_dir().unwrap(),
    )
    .unwrap();
    let resolve = |vars: &[(&str, &str)]| {
        keyveil_agent::identify_context(&[("/mock/opencode".into(), Vec::new())], &inv, vars)
    };
    let with = resolve(&full);
    let without = resolve(&plain);
    let matching = env::var("OPENCODE_SESSION_ID").ok()
        == env::var("KEYVEIL_OPENCODE_SESSION").ok()
        && env::var("KEYVEIL_OPENCODE_SESSION").is_ok();
    fs::write(
        path,
        format!(
            "matching={matching}\ncall={}\nwith={}\nwithout={}\n",
            env::var("KEYVEIL_OPENCODE_CALL").is_ok(),
            with.model.value.unwrap_or_default(),
            without.model.value.unwrap_or_default()
        ),
    )
    .unwrap();
    if parallel {
        let peer = path.with_file_name(if path.file_name().unwrap() == "result" {
            "result-peer"
        } else {
            "result"
        });
        let expected_call = if path.file_name().unwrap() == "result" {
            "tool_probe"
        } else {
            "tool_peer"
        };
        if matching {
            assert_eq!(env::var("KEYVEIL_OPENCODE_CALL").unwrap(), expected_call);
        }
        fs::write(path.with_extension("ready"), "ready").unwrap();
        let start = Instant::now();
        while !peer.with_extension("ready").exists() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "shell calls did not overlap"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        fs::write(path.with_extension("done"), "overlapped").unwrap();
    }
}
fn event(name: &str, json: &str) -> String {
    format!("event: {name}\ndata: {json}\n\n")
}
fn shell_word(path: &Path) -> String {
    format!(
        "'{}'",
        path.to_str()
            .expect("UTF-8 probe path")
            .replace('\'', "'\"'\"'")
    )
}
fn tool_input(command: &str, description: &str) -> String {
    serde_json::json!({"command": command, "description": description}).to_string()
}
fn response(command: &str, tools: bool) -> String {
    let mut result = event(
        "message_start",
        r#"{"type":"message_start","message":{"id":"msg_probe","type":"message","role":"assistant","model":"claude-sonnet-4-6","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":1,"output_tokens":0}}}"#,
    );
    if tools {
        let input = tool_input(command, "Run isolated metadata probe");
        let escaped = input.replace('\\', "\\\\").replace('"', "\\\"");
        result += &event(
            "content_block_start",
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"tool_probe","name":"shell","input":{}}}"#,
        );
        result += &event(
            "content_block_delta",
            &format!(
                r#"{{"type":"content_block_delta","index":0,"delta":{{"type":"input_json_delta","partial_json":"{escaped}"}}}}"#
            ),
        );
    } else {
        result += &event(
            "content_block_start",
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
        );
        result += &event(
            "content_block_delta",
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Done"}}"#,
        );
    }
    result += &event(
        "content_block_stop",
        r#"{"type":"content_block_stop","index":0}"#,
    );
    if tools && command.ends_with("--parallel") {
        let (base, suffix) = command
            .rsplit_once("/result")
            .expect("probe result filename");
        let second = format!("{base}/result-peer{suffix}");
        let input = tool_input(&second, "Run peer metadata probe");
        let escaped = input.replace('\\', "\\\\").replace('"', "\\\"");
        result += &event(
            "content_block_start",
            r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"tool_peer","name":"shell","input":{}}}"#,
        );
        result += &event(
            "content_block_delta",
            &format!(
                r#"{{"type":"content_block_delta","index":1,"delta":{{"type":"input_json_delta","partial_json":"{escaped}"}}}}"#
            ),
        );
        result += &event(
            "content_block_stop",
            r#"{"type":"content_block_stop","index":1}"#,
        );
    }
    result += &event(
        "message_delta",
        &format!(
            r#"{{"type":"message_delta","delta":{{"stop_reason":"{}","stop_sequence":null}},"usage":{{"output_tokens":1}}}}"#,
            if tools { "tool_use" } else { "end_turn" }
        ),
    );
    result += &event("message_stop", r#"{"type":"message_stop"}"#);
    result
}
fn chat_response(command: &str, tools: bool) -> String {
    use serde_json::json;
    let chunk = |delta: serde_json::Value, finish: Option<&str>| {
        let event = json!({"id":"chatcmpl-fixture", "object":"chat.completion.chunk",
            "created":1, "model":"deepseek-v4-flash",
            "choices":[{"index":0,"delta":delta,"finish_reason":finish}]});
        format!("data: {event}\n\n")
    };
    let (delta, reason) = if tools {
        (
            json!({"role":"assistant","tool_calls":[{"index":0,"id":"call_fixture","type":"function",
            "function":{"name":"shell","arguments":tool_input(command,"Check model selection")}}]}),
            "tool_calls",
        )
    } else {
        (json!({"role":"assistant","content":"Done"}), "stop")
    };
    chunk(delta, None) + &chunk(json!({}), Some(reason)) + "data: [DONE]\n\n"
}
fn http(mut socket: TcpStream, command: &str, deepseek: bool) {
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut bytes = Vec::new();
    let mut buffer = [0; 8192];
    let mut header_end = None;
    loop {
        let n = socket.read(&mut buffer).unwrap_or(0);
        if n == 0 {
            return;
        }
        bytes.extend_from_slice(&buffer[..n]);
        if bytes.len() > 2_000_000 {
            return;
        }
        if header_end.is_none() {
            header_end = bytes
                .windows(4)
                .position(|part| part == b"\r\n\r\n")
                .map(|pos| pos + 4);
        }
        if let Some(end) = header_end {
            let header = String::from_utf8_lossy(&bytes[..end]);
            let length = header
                .lines()
                .find_map(|line| {
                    line.split_once(':')
                        .filter(|(key, _)| key.eq_ignore_ascii_case("content-length"))
                        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            if bytes.len() >= end + length {
                break;
            }
        }
    }
    let request = String::from_utf8_lossy(&bytes);
    let body = if deepseek {
        let json: serde_json::Value =
            serde_json::from_slice(&bytes[header_end.unwrap()..]).unwrap();
        assert!(request.starts_with("POST /v1/chat/completions "));
        assert_eq!(json["model"], "deepseek-v4-flash");
        let tools = json["tools"].is_array()
            && !json["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["role"] == "tool");
        chat_response(command, tools)
    } else {
        response(
            command,
            request.contains("\"tools\"") && !request.contains("tool_result"),
        )
    };
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = socket.write_all(reply.as_bytes());
}
fn run(root: &Path, opencode: &Path, plugin: &Path) {
    loopback();
    assert!(
        fs::read_to_string("/proc/net/route")
            .unwrap()
            .lines()
            .skip(1)
            .all(|line| line.split_whitespace().next() == Some("lo")),
        "non-loopback network route in isolated probe"
    );
    for scenario in ["off", "on", "parallel", "deepseek"] {
        let enabled = scenario != "off";
        let parallel = scenario == "parallel";
        let deepseek = scenario == "deepseek";
        let dir = root.join(scenario);
        fs::create_dir_all(dir.join("config/opencode/plugins")).unwrap();
        fs::create_dir_all(dir.join("work")).unwrap();
        if enabled {
            fs::copy(plugin, dir.join("config/opencode/plugins/keyveil.js")).unwrap();
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        if deepseek {
            let config = serde_json::json!({
                "enabled_providers": ["deepseek"],
                "model":"deepseek/deepseek-v4-flash","small_model":"deepseek/deepseek-v4-flash",
                "provider": {"deepseek": {
                    "npm": "@ai-sdk/openai-compatible",
                    "options": {"baseURL":format!("http://{address}/v1"),"apiKey":"dummy"},
                    "models": {"deepseek-v4-flash":{"name":"DeepSeek","limit":{"context":64000,"output":2000}}}
                }},
                "permission":{"*":"allow"}, "share":"disabled","snapshot":false
            });
            fs::write(
                dir.join("config/opencode/opencode.json"),
                config.to_string(),
            )
            .unwrap();
        } else {
            fs::write(dir.join("config/opencode/opencode.json"),format!(r#"{{"model":"anthropic/claude-opus-4-6","small_model":"anthropic/claude-opus-4-6","enabled_providers":["anthropic"],"provider":{{"anthropic":{{"npm":"@ai-sdk/anthropic","name":"Isolated","options":{{"baseURL":"http://{address}/v1","apiKey":"dummy"}},"models":{{"claude-sonnet-4-6":{{"name":"Plugin model","limit":{{"context":10000,"output":1000}}}},"claude-opus-4-6":{{"name":"Fallback model","limit":{{"context":10000,"output":1000}}}}}}}}}},"permission":{{"*":"allow"}},"share":"disabled","snapshot":false}}"#)).unwrap();
        };
        let result = dir.join("result");
        let command = format!(
            "{} --probe {}{}",
            shell_word(&env::current_exe().unwrap()),
            shell_word(&result),
            if parallel {
                " --parallel"
            } else if deepseek {
                " --deepseek"
            } else {
                ""
            }
        );
        let api = std::thread::spawn(move || {
            for stream in listener.incoming().take(10).flatten() {
                http(stream, &command, deepseek);
            }
        });
        let log = fs::File::create(dir.join("output")).unwrap();
        let mut child = Command::new(opencode)
            .args([
                "run",
                "--standalone",
                "--auto",
                "--format",
                "json",
                "-m",
                if deepseek {
                    "deepseek/deepseek-v4-flash"
                } else {
                    "anthropic/claude-sonnet-4-6"
                },
                "Run the local metadata probe tool now",
            ])
            .env_clear()
            .env("HOME", &dir)
            .env("XDG_CONFIG_HOME", dir.join("config"))
            .env("XDG_DATA_HOME", dir.join("data"))
            .env("XDG_CACHE_HOME", dir.join("cache"))
            .env("PATH", env::var_os("PATH").unwrap())
            .env("OPENCODE_DISABLE_AUTOUPDATE", "true")
            .current_dir(dir.join("work"))
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .process_group(0)
            .spawn()
            .unwrap();
        let started = Instant::now();
        while child.try_wait().unwrap().is_none() && started.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(50));
        }
        unsafe {
            kill(-(child.id() as i32), 9);
        }
        let status = child.wait().unwrap();
        assert!(status.success(), "isolated OpenCode failed");
        drop(api);
        let value = fs::read_to_string(&result).expect("shell did not invoke the metadata probe");
        if deepseek {
            assert_eq!(value, "deepseek model verified; local endpoint unknown");
            println!("{value}");
            continue;
        }
        if parallel {
            for path in [&result, &result.with_file_name("result-peer")] {
                let value = fs::read_to_string(path).unwrap();
                assert!(path.with_extension("ready").exists());
                assert!(
                    path.with_extension("done").exists(),
                    "both probes must cross the barrier"
                );
                assert!(
                    value
                        == "matching=true\ncall=true\nwith=claude-sonnet-4-6\nwithout=claude-opus-4-6\n"
                        || value
                            == "matching=false\ncall=false\nwith=claude-opus-4-6\nwithout=claude-opus-4-6\n"
                );
                println!("parallel=true\n{value}");
            }
            continue;
        }
        let expected = if enabled {
            "matching=true\ncall=true\nwith=claude-sonnet-4-6\nwithout=claude-opus-4-6\n"
        } else {
            "matching=false\ncall=false\nwith=claude-opus-4-6\nwithout=claude-opus-4-6\n"
        };
        assert_eq!(
            value, expected,
            "plugin contribution differs from expected routing metadata"
        );
        println!("plugin={enabled}\n{value}");
    }
}
fn main() {
    let args: Vec<_> = env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--probe") => probe(Path::new(&args[2])),
        Some("--isolated") => run(
            Path::new(&args[2]),
            Path::new(&args[3]),
            Path::new(&args[4]),
        ),
        _ => {
            let root =
                env::temp_dir().join(format!("keyveil-opencode-plugin-{}", std::process::id()));
            fs::create_dir(&root).unwrap();
            let status = Command::new("unshare")
                .args(["--user", "--map-root-user", "--net"])
                .arg(env::current_exe().unwrap())
                .arg("--isolated")
                .arg(&root)
                .arg(args.get(1).expect("absolute OpenCode path"))
                .arg(
                    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("../../integrations/opencode/keyveil.js"),
                )
                .status()
                .unwrap();
            println!("isolated_status={status}");
            fs::remove_dir_all(root).unwrap();
            assert!(status.success(), "isolated experiment failed");
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_probe_preserves_spaces_and_apostrophes_in_paths() {
        assert_eq!(
            shell_word(Path::new("/work/with space/probe")),
            "'/work/with space/probe'"
        );
        assert_eq!(
            shell_word(Path::new("/tmp/a'b/result")),
            "'/tmp/a'\"'\"'b/result'"
        );
    }
    #[test]
    fn tool_stream_round_trips_quoted_command_and_distinct_peer_path() {
        let command = format!(
            "{} --probe {} --parallel",
            shell_word(Path::new("/work/with space/probe")),
            shell_word(Path::new("/tmp/a\"b/result"))
        );
        let stream = response(&command, true);
        let inputs: Vec<serde_json::Value> = stream
            .lines()
            .filter_map(|line| {
                let event: serde_json::Value =
                    serde_json::from_str(line.strip_prefix("data: ")?).ok()?;
                let input = event.get("delta")?.get("partial_json")?.as_str()?;
                Some(serde_json::from_str(input).expect("valid tool input JSON"))
            })
            .collect();
        assert_eq!(inputs.len(), 2);
        assert_eq!(inputs[0]["command"], command);
        assert_eq!(
            inputs[1]["command"],
            command.replace("/result'", "/result-peer'")
        );
    }
    #[test]
    fn sse_tool_stream_has_explicit_tool_stop() {
        let stream = response("/fixture --probe /result", true);
        assert!(stream.contains("input_json_delta"));
        assert!(stream.contains("tool_use"));
        assert!(stream.ends_with("event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"));
    }
    #[test]
    fn parallel_stream_contains_distinct_calls_and_outputs() {
        let stream = response("/fixture --probe /result --parallel", true);
        assert!(stream.contains("tool_probe"));
        assert!(stream.contains("tool_peer"));
        assert!(stream.contains("/result-peer --parallel"));
        assert_eq!(stream.matches("event: content_block_stop").count(), 2);
    }
}
