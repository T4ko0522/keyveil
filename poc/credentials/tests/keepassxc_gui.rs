//! Isolated, opt-in GUI compatibility observations with synthetic data only.
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

struct Service(Child);
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn run(program: &str, args: &[&str]) -> std::process::Output {
    Command::new(program).args(args).output().unwrap()
}
fn find(name: &str) -> std::path::PathBuf {
    env::split_paths(&env::var_os("PATH").unwrap())
        .map(|p| p.join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("{name} is not in PATH"))
}
fn isolate(name: &str) -> bool {
    let exe = env::current_exe().unwrap();
    if exe == Path::new("/test") {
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
    let tools = [
        "keepassxc",
        "keepassxc-cli",
        "keepassxc-proxy",
        "Xvfb",
        "xdotool",
        "ssh-agent",
        "ssh-add",
        "ssh-keygen",
        "sh",
    ];
    let mut cmd = Command::new("bwrap");
    cmd.args([
        "--unshare-all",
        "--die-with-parent",
        "--clearenv",
        "--ro-bind",
        "/nix/store",
        "/nix/store",
        "--ro-bind",
    ])
    .arg(exe)
    .arg("/test")
    .args([
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
        "--tmpfs",
        "/etc",
        "--dir",
        "/bin",
        "--dir",
        "/home",
        "--dir",
        "/home/fixture",
        "--setenv",
        "HOME",
        "/home/fixture",
        "--setenv",
        "XDG_RUNTIME_DIR",
        "/tmp/runtime",
        "--setenv",
        "DISPLAY",
        ":79",
        "--setenv",
        "QT_QPA_PLATFORM",
        "xcb",
        "--setenv",
        "PATH",
        "/bin",
        "--setenv",
        "HOST_NET",
    ])
    .arg(fs::read_link("/proc/self/ns/net").unwrap());
    for tool in tools {
        let found = fs::canonicalize(find(tool)).unwrap();
        assert!(found.starts_with("/nix/store"));
        cmd.arg("--setenv")
            .arg(format!(
                "TOOL_{}",
                tool.replace('-', "_").to_ascii_uppercase()
            ))
            .arg(found);
    }
    cmd.arg("--symlink")
        .arg(fs::canonicalize(find("sh")).unwrap())
        .arg("/bin/sh");
    let out = cmd
        .args([
            "--chdir",
            "/tmp",
            "--",
            "/test",
            "--ignored",
            "--exact",
            name,
            "--nocapture",
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success()
            && stdout
                .lines()
                .any(|line| line == "KEYVEIL_KEEPASSXC_GUI ok")
            && stdout.contains(&format!("test {name} ... ok"))
            && stdout.contains("1 passed"),
        "isolated test did not pass: {stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    true
}
fn tool(name: &str) -> String {
    env::var(format!(
        "TOOL_{}",
        name.replace('-', "_").to_ascii_uppercase()
    ))
    .unwrap()
}
fn wait_for(mut predicate: impl FnMut() -> bool, failure: &str) {
    let start = Instant::now();
    while !predicate() {
        assert!(start.elapsed() < Duration::from_secs(20), "{failure}");
        thread::sleep(Duration::from_millis(50));
    }
}
fn windows() -> String {
    String::from_utf8_lossy(&run(&tool("xdotool"), &["search", "--name", "."]).stdout).into_owned()
}
fn has_window_title(name: &str) -> bool {
    windows().lines().any(|id| {
        String::from_utf8_lossy(&run(&tool("xdotool"), &["getwindowname", id]).stdout)
            .contains(name)
    })
}
fn cli(args: &[&str], input: &[u8]) {
    let mut p = Command::new(tool("keepassxc-cli"))
        .args(args)
        .env("QT_QPA_PLATFORM", "offscreen")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(input).unwrap();
    assert!(p.wait().unwrap().success());
}
fn agent_count() -> usize {
    let out = Command::new(tool("ssh-add"))
        .arg("-l")
        .env("SSH_AUTH_SOCK", "/tmp/agent.sock")
        .output()
        .unwrap();
    if out.status.success() {
        String::from_utf8_lossy(&out.stdout).lines().count()
    } else {
        assert_eq!(out.status.code(), Some(1));
        0
    }
}
fn browser_request(input: &str) -> String {
    let mut proxy = Service(
        Command::new(tool("keepassxc-proxy"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    wait_for(
        || {
            let descriptors = fs::read_dir(format!("/proc/{}/fd", proxy.0.id()));
            let Ok(descriptors) = descriptors else {
                return false;
            };
            let sockets: Vec<_> = descriptors
                .filter_map(Result::ok)
                .filter_map(|entry| fs::read_link(entry.path()).ok())
                .filter_map(|target| {
                    target
                        .to_str()?
                        .strip_prefix("socket:[")?
                        .strip_suffix(']')
                        .map(str::to_owned)
                })
                .collect();
            fs::read_to_string("/proc/net/unix")
                .unwrap()
                .lines()
                .any(|line| {
                    let parts: Vec<_> = line.split_whitespace().collect();
                    parts.len() >= 7
                        && parts[5] == "03"
                        && sockets.iter().any(|socket| socket == parts[6])
                })
        },
        "browser proxy did not connect",
    );
    let mut stdin = proxy.0.stdin.take().unwrap();
    stdin
        .write_all(&(input.len() as u32).to_le_bytes())
        .unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    stdin.flush().unwrap();
    let mut stdout = proxy.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut len = [0u8; 4];
        stdout.read_exact(&mut len).unwrap();
        let size = u32::from_le_bytes(len) as usize;
        assert!(size < 4096);
        let mut data = vec![0; size];
        stdout.read_exact(&mut data).unwrap();
        let _ = tx.send(String::from_utf8(data).unwrap());
    });
    let output = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("browser proxy did not reply");
    drop(stdin);
    output
}
#[test]
#[ignore = "requires keepassxc, Xvfb, xdotool, ssh-agent and bubblewrap"]
fn gui_unlock_cancel_and_retry() {
    if isolate("gui_unlock_cancel_and_retry") {
        return;
    }
    let proc = fs::metadata("/proc/self").unwrap();
    fs::write(
        "/etc/passwd",
        format!(
            "fixture:x:{}:{}:Fixture:/home/fixture:/bin/sh\n",
            proc.uid(),
            proc.gid()
        ),
    )
    .unwrap();
    fs::create_dir_all("/tmp/runtime").unwrap();
    fs::set_permissions("/tmp/runtime", fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir_all("/tmp/.X11-unix").unwrap();
    let _x = Service(
        Command::new(tool("Xvfb"))
            .args([
                ":79",
                "-screen",
                "0",
                "1280x900x24",
                "-nolisten",
                "tcp",
                "-ac",
            ])
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    wait_for(
        || Path::new("/tmp/.X11-unix/X79").exists(),
        "Xvfb did not start",
    );
    let _agent = Service(
        Command::new(tool("ssh-agent"))
            .args(["-D", "-a", "/tmp/agent.sock"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    wait_for(
        || Path::new("/tmp/agent.sock").exists(),
        "ssh-agent socket not created",
    );
    assert!(
        run(
            &tool("ssh-keygen"),
            &["-q", "-t", "ed25519", "-N", "", "-f", "/tmp/id_fixture"]
        )
        .status
        .success()
    );
    cli(
        &["db-create", "-p", "/tmp/fixture.kdbx"],
        b"fixture-password\nfixture-password\n",
    );
    cli(
        &["add", "/tmp/fixture.kdbx", "fixture"],
        b"fixture-password\n",
    );
    fs::write("/tmp/settings.xml",r#"<EntrySettings><AllowUseOfSshKey>true</AllowUseOfSshKey><AddAtDatabaseOpen>true</AddAtDatabaseOpen><RemoveAtDatabaseClose>true</RemoveAtDatabaseClose><Location><SelectedType>file</SelectedType><FileName>/tmp/id_fixture</FileName></Location></EntrySettings>"#).unwrap();
    cli(
        &[
            "attachment-import",
            "/tmp/fixture.kdbx",
            "fixture",
            "KeeAgent.settings",
            "/tmp/settings.xml",
        ],
        b"fixture-password\n",
    );
    fs::write(
        "/tmp/config.ini",
        "[SSHAgent]\nEnabled=true\n[Browser]\nEnabled=true\n",
    )
    .unwrap();
    let _app = Service(
        Command::new(tool("keepassxc"))
            .args(["--config", "/tmp/config.ini", "/tmp/fixture.kdbx"])
            .env("SSH_AUTH_SOCK", "/tmp/agent.sock")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    wait_for(
        || has_window_title("fixture.kdbx [Locked]"),
        "KeePassXC lock screen did not appear",
    );
    let search = run(&tool("xdotool"), &["search", "--name", "fixture.kdbx"]);
    let ids = String::from_utf8(search.stdout).unwrap();
    let id = ids.lines().last().unwrap();
    assert!(
        run(&tool("xdotool"), &["windowfocus", "--sync", id])
            .status
            .success()
    );
    assert_eq!(agent_count(), 0);
    wait_for(
        || {
            Path::new(
                "/tmp/runtime/app/org.keepassxc.KeePassXC/org.keepassxc.KeePassXC.BrowserServer",
            )
            .exists()
        },
        "browser socket did not start",
    );
    let result = browser_request(r#"{"action":"get-logins","clientID":"fixture"}"#);
    assert!(result.contains(r#""errorCode":"3""#), "{result}");
    // The public key and nonce below are fixtures from the upstream browser tests.
    let result = browser_request(
        r#"{"action":"change-public-keys","clientID":"fixture","publicKey":"UIIPObeoya1G8g1M5omgyoPR/j1mR1HlYHu0wHCgMhA=","nonce":"zBKdvTjL5bgWaKMCTut/8soM/uoMrFoZ"}"#,
    );
    assert!(result.contains(r#""success":"true""#), "{result}");
    let result = browser_request(r#"{"action":"get-logins","clientID":"fixture"}"#);
    assert!(result.contains(r#""errorCode":"1""#), "{result}");
    assert!(
        run(
            &tool("xdotool"),
            &["type", "--clearmodifiers", "fixture-password"]
        )
        .status
        .success()
    );
    assert!(run(&tool("xdotool"), &["key", "ctrl+w"]).status.success());
    wait_for(
        || !has_window_title("fixture.kdbx"),
        "database did not close",
    );
    assert_eq!(agent_count(), 0);
    assert!(run(&tool("xdotool"), &["key", "ctrl+o"]).status.success());
    wait_for(
        || has_window_title("Open database"),
        "open dialog did not appear",
    );
    assert!(
        run(
            &tool("xdotool"),
            &["type", "--clearmodifiers", "/tmp/fixture.kdbx"]
        )
        .status
        .success()
    );
    assert!(run(&tool("xdotool"), &["key", "Return"]).status.success());
    wait_for(
        || has_window_title("fixture.kdbx [Locked]"),
        "database did not reopen",
    );
    assert!(
        run(
            &tool("xdotool"),
            &["type", "--clearmodifiers", "fixture-password"]
        )
        .status
        .success()
    );
    assert!(run(&tool("xdotool"), &["key", "Return"]).status.success());
    wait_for(
        || has_window_title("fixture.kdbx - KeePassXC"),
        "database did not unlock",
    );
    wait_for(|| agent_count() == 1, "KeePassXC did not add identity");
    let result = browser_request(r#"{"action":"get-logins","clientID":"fixture"}"#);
    assert!(result.contains(r#""errorCode":"8""#), "{result}");
    assert!(
        run(&tool("xdotool"), &["windowfocus", "--sync", id])
            .status
            .success()
    );
    assert!(run(&tool("xdotool"), &["key", "ctrl+l"]).status.success());
    wait_for(
        || has_window_title("fixture.kdbx [Locked]"),
        "database did not lock",
    );
    wait_for(
        || agent_count() == 0,
        "KeePassXC did not remove identity on lock",
    );
    assert!(
        run(
            &tool("xdotool"),
            &["type", "--clearmodifiers", "fixture-password"]
        )
        .status
        .success()
    );
    assert!(run(&tool("xdotool"), &["key", "Return"]).status.success());
    wait_for(
        || has_window_title("fixture.kdbx - KeePassXC"),
        "database did not unlock again",
    );
    wait_for(|| agent_count() == 1, "KeePassXC did not re-add identity");
    println!("KEYVEIL_KEEPASSXC_GUI ok");
}
