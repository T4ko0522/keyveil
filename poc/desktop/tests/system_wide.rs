use std::{
    fs,
    io::Read,
    os::unix::net::UnixDatagram,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
#[ignore = "requires unprivileged user and mount namespaces"]
fn isolated_system_wide_request_accepts_reply_and_cleans_up() {
    if std::env::var_os("KEYVEIL_PRIVATE_MOUNT").is_none() {
        assert!(
            Command::new("unshare")
                .args(["--user", "--map-root-user", "--mount", "--fork"])
                .arg(std::env::current_exe().unwrap())
                .args([
                    "--ignored",
                    "--exact",
                    "isolated_system_wide_request_accepts_reply_and_cleans_up",
                    "--nocapture"
                ])
                .env(
                    "KEYVEIL_PRIVATE_MOUNT",
                    fs::read_link("/proc/self/ns/mnt").unwrap()
                )
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    assert_ne!(
        fs::read_link("/proc/self/ns/mnt").unwrap().as_os_str(),
        std::env::var_os("KEYVEIL_PRIVATE_MOUNT").unwrap()
    );
    assert!(
        Command::new("mount")
            .args(["--make-rprivate", "/"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("mount")
            .args(["-t", "tmpfs", "-o", "mode=755", "tmpfs", "/run"])
            .status()
            .unwrap()
            .success()
    );
    fs::create_dir_all("/run/systemd/ask-password").unwrap();
    for mode in ["answer", "cancel", "expire"] {
        let mut child = Command::new("systemd-ask-password")
            .args(["--no-tty", "--timeout=2", "fixture"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        let (file, text) = loop {
            if let Some(value) = fs::read_dir("/run/systemd/ask-password")
                .unwrap()
                .flatten()
                .find_map(|e| {
                    if !e.file_name().to_string_lossy().starts_with("ask.") {
                        return None;
                    }
                    let text = fs::read_to_string(e.path()).ok()?;
                    text.contains("Socket=").then_some((e.path(), text))
                })
            {
                break value;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        };
        let socket = text
            .lines()
            .find_map(|s| s.strip_prefix("Socket="))
            .unwrap();
        let agent = UnixDatagram::unbound().unwrap();
        if mode != "expire" {
            agent
                .send_to(
                    if mode == "cancel" {
                        b"-"
                    } else {
                        b"+fixture-value\0"
                    },
                    socket,
                )
                .unwrap();
        }
        assert_eq!(child.wait().unwrap().success(), mode == "answer");
        let mut output = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut output)
            .unwrap();
        assert_eq!(
            output,
            if mode == "answer" {
                "fixture-value\n"
            } else {
                ""
            }
        );
        assert!(!file.exists());
        assert!(!std::path::Path::new(socket).exists());
        assert!(agent.send_to(b"+late\0", socket).is_err());
    }
}
