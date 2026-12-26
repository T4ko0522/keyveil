//! Opt-in observations. No user's home, keys, configuration or network access.
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[path = "../../../crates/credentials/src/askpass.rs"]
#[allow(dead_code)]
mod askpass;

#[test]
fn askpass_reply_and_cancellation_are_distinct() {
    assert_eq!(
        input_reply("Database password", Some("fixture")),
        Some(b"fixture\n".to_vec())
    );
    assert_eq!(input_reply("Database password", None), None);
    assert_eq!(input_reply("Database password", Some("bad\nreply")), None);
    assert_eq!(base64(b"f"), "Zg==");
    assert_eq!(base64(b"fo"), "Zm8=");
    assert_eq!(base64(b"foo"), "Zm9v");
}

fn base64(input: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::new();
    for chunk in input.chunks(3) {
        let a = chunk[0];
        let b = chunk.get(1).copied().unwrap_or(0);
        let c = chunk.get(2).copied().unwrap_or(0);
        output.push(ALPHABET[(a >> 2) as usize] as char);
        output.push(ALPHABET[((a & 3) << 4 | b >> 4) as usize] as char);
        output.push(if chunk.len() > 1 {
            ALPHABET[((b & 15) << 2 | c >> 6) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            ALPHABET[(c & 63) as usize] as char
        } else {
            '='
        });
    }
    output
}

fn input_reply(prompt: &str, answer: Option<&str>) -> Option<Vec<u8>> {
    struct FixtureUi<'a> {
        expected: &'a str,
        answer: Option<&'a str>,
        received: bool,
    }
    impl askpass::Ui for FixtureUi<'_> {
        fn input(&mut self, prompt: &str) -> Option<rune_edit::SecretString> {
            assert_eq!(prompt, self.expected);
            assert!(!self.received, "a response must not be requested twice");
            self.received = true;
            self.answer.take().map(rune_edit::SecretString::new)
        }
        fn confirm(&mut self, _: &str) -> bool {
            panic!("unexpected confirmation")
        }
        fn notify(&mut self, _: &str) {
            panic!("unexpected notification")
        }
    }
    let mut ui = FixtureUi {
        expected: prompt,
        answer,
        received: false,
    };
    let mut response = Vec::new();
    let result = askpass::run(None, prompt, &mut ui, &mut response);
    assert!(ui.received);
    result.ok().map(|()| response)
}

#[test]
#[ignore = "requires OpenVPN and bubblewrap from the Nix store"]
fn openvpn_password_and_static_challenge_have_distinct_prompts() {
    if isolate(
        "openvpn_password_and_static_challenge_have_distinct_prompts",
        "openvpn",
    ) {
        return;
    }
    for challenge in [false, true] {
        for cancelled in [false, true] {
            let mut management = management(challenge);
            let prompt = management.password_prompt();
            assert!(prompt.starts_with(">PASSWORD:Need 'Auth' username/password"));
            assert_eq!(prompt.contains("SC:0,Fixture response"), challenge);
            let username = input_reply("OpenVPN username", Some("fixture-user")).unwrap();
            let password = input_reply(
                "OpenVPN password",
                (challenge || !cancelled).then_some("example-fixture"),
            );
            let response = if challenge {
                input_reply(
                    "Fixture response",
                    (!cancelled).then_some("fixture-response"),
                )
                .map(|response| {
                    let password = password.unwrap();
                    format!(
                        "SCRV1:{}:{}\n",
                        base64(password.strip_suffix(b"\n").unwrap()),
                        base64(response.strip_suffix(b"\n").unwrap())
                    )
                    .into_bytes()
                })
            } else {
                password
            };
            if let Some(response) = response {
                management.answer("username", &username);
                management.answer("password", &response);
            }
            assert_eq!(management.commands, if cancelled { 0 } else { 2 });
            management.disconnect();
        }
    }
}

#[test]
#[ignore = "requires KeePassXC and bubblewrap from the Nix store"]
fn keepassxc_cli_reads_a_password_only_from_its_own_stream() {
    if isolate(
        "keepassxc_cli_reads_a_password_only_from_its_own_stream",
        "keepassxc-cli",
    ) {
        return;
    }
    // All input is synthetic and the disposable database lives on tmpfs.
    assert!(database(
        &["db-create", "-p"],
        b"example-fixture\nexample-fixture\n"
    ));
    let cancelled = input_reply("KeePassXC database password", None);
    assert!(cancelled.is_none());
    assert!(!database(
        &["db-info"],
        cancelled.as_deref().unwrap_or_default()
    ));
    let response = input_reply("KeePassXC database password", Some("example-fixture")).unwrap();
    assert!(database(&["db-info"], &response));
}

// Only the re-executed test inside bubblewrap can contact a child process.
fn isolate(name: &str, tool: &str) -> bool {
    let exe = env::current_exe().unwrap();
    if exe == Path::new("/app-test") {
        assert_ne!(
            fs::read_link("/proc/self/ns/net").unwrap(),
            Path::new(&env::var_os("HOST_NET").unwrap())
        );
        assert_eq!(
            fs::read_to_string("/proc/net/route")
                .unwrap()
                .lines()
                .count(),
            1
        );
        return false;
    }
    let program = env::split_paths(&env::var_os("PATH").unwrap())
        .map(|p| p.join(tool))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("missing {tool}"));
    let program = fs::canonicalize(program).unwrap();
    assert!(program.starts_with("/nix/store"));
    let mut command = Command::new("bwrap");
    command
        .args([
            "--unshare-all",
            "--die-with-parent",
            "--clearenv",
            "--ro-bind",
            "/nix/store",
            "/nix/store",
            "--ro-bind",
        ])
        .arg(exe)
        .arg("/app-test")
        .args([
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--tmpfs",
            "/tmp",
            "--dir",
            "/home/fixture",
            "--setenv",
            "HOME",
            "/home/fixture",
            "--setenv",
            "QT_QPA_PLATFORM",
            "offscreen",
            "--setenv",
            "HOST_NET",
        ])
        .arg(fs::read_link("/proc/self/ns/net").unwrap())
        .args(["--setenv", "APPLICATION"])
        .arg(program);
    if tool == "openvpn" {
        command.args(["--ro-bind", "/etc/ssl/certs/ca-certificates.crt", "/ca.crt"]);
    }
    let result = command
        .args([
            "--chdir",
            "/tmp",
            "--",
            "/app-test",
            "--ignored",
            "--exact",
            name,
            "--nocapture",
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
        "isolated {tool} failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    true
}

struct Client(Child);
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn application() -> Command {
    let mut command = Command::new(env::var_os("APPLICATION").unwrap());
    command.stdout(Stdio::null()).stderr(Stdio::null());
    command
}

fn database(args: &[&str], input: &[u8]) -> bool {
    let mut client = Client(
        application()
            .args(args)
            .arg("/tmp/fixture.kdbx")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    client.0.stdin.take().unwrap().write_all(input).unwrap();
    let start = Instant::now();
    loop {
        if let Some(status) = client.0.try_wait().unwrap() {
            return status.success();
        }
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "database prompt did not complete"
        );
        thread::sleep(Duration::from_millis(25));
    }
}

struct Management {
    child: Client,
    channel: BufReader<UnixStream>,
    commands: usize,
}

impl Management {
    fn line_matching(&mut self, prefix: &str) -> String {
        for _ in 0..16 {
            let mut line = String::new();
            assert!(self.channel.read_line(&mut line).unwrap() > 0);
            if line.starts_with(prefix) {
                return line;
            }
        }
        panic!("missing management response {prefix}")
    }

    fn password_prompt(&mut self) -> String {
        self.line_matching(">PASSWORD:")
    }

    fn answer(&mut self, kind: &str, reply: &[u8]) {
        let value = std::str::from_utf8(reply)
            .unwrap()
            .strip_suffix('\n')
            .unwrap();
        assert!(!value.contains(['\n', '\r', '\0', '"', '\\']));
        writeln!(self.channel.get_mut(), "{kind} \"Auth\" \"{value}\"").unwrap();
        self.commands += 1;
        let result = self.line_matching("SUCCESS:");
        assert!(result.contains(kind) && result.contains("entered"));
    }

    fn disconnect(mut self) {
        drop(self.channel);
        let start = Instant::now();
        while self.child.0.try_wait().unwrap().is_none() {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "did not stop on disconnect"
            );
            thread::sleep(Duration::from_millis(25));
        }
    }
}

fn management(challenge: bool) -> Management {
    let path = PathBuf::from(format!("/tmp/management-{challenge}"));
    let socket = UnixListener::bind(&path).unwrap();
    socket.set_nonblocking(true).unwrap();
    let mut vpn = application();
    vpn.args([
        "--client",
        "--dev",
        "null",
        "--remote",
        "127.0.0.1",
        "1194",
        "--proto",
        "tcp-client",
        "--ca",
        "/ca.crt",
        "--auth-user-pass",
        "--auth-nocache",
        "--management",
    ])
    .arg(&path)
    .args([
        "unix",
        "--management-client",
        "--management-query-passwords",
    ])
    .stdin(Stdio::null());
    if challenge {
        vpn.args(["--static-challenge", "Fixture response", "0"]);
    }
    let mut child = Client(vpn.spawn().unwrap());
    let start = Instant::now();
    let channel = loop {
        match socket.accept() {
            Ok((channel, _)) => break channel,
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(
                    child.0.try_wait().unwrap().is_none(),
                    "OpenVPN exited before management connection"
                );
                assert!(
                    start.elapsed() < Duration::from_secs(6),
                    "management connection timed out"
                );
                thread::sleep(Duration::from_millis(20));
            }
            Err(err) => panic!("{err}"),
        }
    };
    channel
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    fs::remove_file(path).unwrap();
    Management {
        child,
        channel: BufReader::new(channel),
        commands: 0,
    }
}
