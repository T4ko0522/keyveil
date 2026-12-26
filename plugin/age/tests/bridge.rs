#![forbid(unsafe_code)]
use rune_edit::SecretString;
use std::{
    env, fs,
    io::{self, Write},
    process::{Command, ExitCode},
};

#[path = "../bridge.rs"]
mod keyveil;

// The same Rust fixture plays both processes, without a test harness
// writing its own progress messages to the PIN response pipe.
fn main() -> ExitCode {
    let role = env::var_os("KEYVEIL_AGE_TEST_CASE");
    let arg = role.as_ref().and_then(|_| env::args().nth(1));
    match arg.as_deref() {
        Some("--age-plugin=identity-v1") => {
            assert!(keyveil::identity());
            let mut panel = keyveil::Panel::default();
            if role.as_deref() == Some("no-panel".as_ref()) {
                keyveil::touch(&mut panel, false).unwrap().complete();
                assert!(!std::path::Path::new("closed").exists());
                return ExitCode::SUCCESS;
            }
            if role.as_deref() == Some("no-pin".as_ref()) {
                keyveil::touch(&mut panel, true).unwrap().complete();
                assert!(std::path::Path::new("closed").exists());
                return ExitCode::SUCCESS;
            }
            let result = keyveil::pin(&mut panel);
            if role.as_deref() == Some("cancel".as_ref())
                || role.as_deref() == Some("oversized".as_ref())
                || role.as_deref() == Some("partial".as_ref())
                || role.as_deref() == Some("invalid-utf8".as_ref())
            {
                assert!(result.is_none());
                if matches!(role.as_deref(), Some(value) if value == "partial" || value == "invalid-utf8")
                {
                    assert!(keyveil::pin(&mut panel).unwrap().ct_eq_str("654321"));
                    panel.complete();
                }
            } else {
                assert!(result.unwrap().ct_eq_str("012345"));
                if role.as_deref() == Some("abandon".as_ref()) {
                    drop(panel);
                    assert!(std::path::Path::new("closed").exists());
                    return ExitCode::SUCCESS;
                }
                let notice =
                    keyveil::touch(&mut panel, role.as_deref() != Some("no-touch".as_ref()))
                        .unwrap();
                if role.as_deref() == Some("submit".as_ref())
                    || role.as_deref() == Some("no-touch".as_ref())
                {
                    notice.complete();
                } else {
                    drop(notice);
                }
                assert!(std::path::Path::new("closed").exists());
            }
        }
        Some("touch") => {
            use std::os::fd::AsFd;
            let mut control = fs::File::from(io::stderr().as_fd().try_clone_to_owned().unwrap());
            let mut commands = String::new();
            std::io::Read::read_to_string(&mut control, &mut commands).unwrap();
            assert_eq!(commands, "TS");
            fs::write("closed", b"").unwrap();
        }
        Some("pin") => {
            if role.as_deref() == Some("cancel".as_ref()) {
                return ExitCode::FAILURE;
            }
            if role.as_deref() == Some("oversized".as_ref()) {
                io::stdout().write_all(b"\x09").unwrap();
                return ExitCode::SUCCESS;
            }
            let recovery = matches!(role.as_deref(), Some(value) if value == "partial" || value == "invalid-utf8");
            if recovery && !std::path::Path::new("response-sent").exists() {
                fs::write("response-sent", b"").unwrap();
                io::stdout()
                    .write_all(if role.as_deref() == Some("partial".as_ref()) {
                        &b"\x06012"[..]
                    } else {
                        &b"\x06\xff12345"[..]
                    })
                    .unwrap();
                return ExitCode::SUCCESS;
            }
            io::stdout()
                .write_all(if recovery {
                    b"\x06654321"
                } else {
                    b"\x06012345"
                })
                .unwrap();
            io::stdout().flush().unwrap();
            {
                let mut control = String::new();
                use std::os::fd::AsFd;
                let mut pipe =
                    std::fs::File::from(io::stderr().as_fd().try_clone_to_owned().unwrap());
                std::io::Read::read_to_string(&mut pipe, &mut control).unwrap();
                assert_eq!(
                    control,
                    if recovery
                        || role.as_deref() == Some("no-touch".as_ref())
                        || role.as_deref() == Some("abandon".as_ref())
                    {
                        if recovery || role.as_deref() == Some("no-touch".as_ref()) {
                            "S"
                        } else {
                            ""
                        }
                    } else if role.as_deref() == Some("failed".as_ref()) {
                        "T"
                    } else {
                        "TS"
                    }
                );
                fs::write("closed", b"").unwrap();
            }
        }
        None => {
            assert!(!keyveil::identity());
            let dir = tempfile::tempdir().unwrap();
            let parent = dir.path().join("bin/age-plugin-yubikey");
            let child = dir.path().join("libexec/keyveil-plugin-age");
            for exe in [&parent, &child] {
                fs::create_dir(exe.parent().unwrap()).unwrap();
                fs::copy(env::current_exe().unwrap(), exe).unwrap();
            }
            for case in [
                "submit",
                "failed",
                "no-panel",
                "no-touch",
                "no-pin",
                "abandon",
                "oversized",
                "cancel",
                "partial",
                "invalid-utf8",
            ] {
                let _ = fs::remove_file(dir.path().join("closed"));
                let _ = fs::remove_file(dir.path().join("response-sent"));
                let result = Command::new(&parent)
                    .env("KEYVEIL_AGE_TEST_CASE", case)
                    .current_dir(dir.path())
                    .arg("--age-plugin=identity-v1")
                    .output()
                    .unwrap();
                assert!(
                    result.status.success(),
                    "{}",
                    String::from_utf8_lossy(&result.stderr)
                );
                assert!(result.stdout.is_empty());
            }
            fs::copy(env!("CARGO_BIN_EXE_keyveil-plugin-age"), &child).unwrap();
            cancel_queued_pin(dir.path(), &parent);
        }
        _ => panic!("unexpected invocation"),
    }
    ExitCode::SUCCESS
}

// Keep the plugin alive while the age client closes its request pipe.
fn cancel_queued_pin(dir: &std::path::Path, parent: &std::path::Path) {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use std::{
        io::{BufRead, BufReader},
        os::unix::net::UnixListener,
        process::Stdio,
        time::{Duration, Instant},
    };
    fs::create_dir(dir.join("keyveil")).unwrap();
    let listener = UnixListener::bind(dir.join("keyveil/daemon.sock")).unwrap();
    let mut plugin = Command::new(parent)
        .env("KEYVEIL_AGE_TEST_CASE", "cancel")
        .env("XDG_RUNTIME_DIR", dir)
        .env("XDG_CONFIG_HOME", dir)
        .arg("--age-plugin=identity-v1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let timeout = Timespec {
        tv_sec: 5,
        tv_nsec: 0,
    };
    let mut fds = [PollFd::new(&listener, PollFlags::IN)];
    assert_eq!(poll(&mut fds, Some(&timeout)).unwrap(), 1);
    let mut peer = BufReader::new(listener.accept().unwrap().0);
    peer.get_ref()
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut line = String::new();
    assert_ne!(peer.read_line(&mut line).unwrap(), 0);
    drop(plugin.stdin.take());
    let start = Instant::now();
    loop {
        writeln!(peer.get_mut(), "\"Queued\"").unwrap();
        line.clear();
        if peer.read_line(&mut line).unwrap() == 0 {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "orphaned PIN request"
        );
    }
    let result = plugin.wait_with_output().unwrap();
    assert!(result.status.success() && result.stdout.is_empty());
}
