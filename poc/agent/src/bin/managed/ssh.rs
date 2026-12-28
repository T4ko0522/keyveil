//! Offline loopback SSH, with a separate client key and server host key.
use super::{
    input::{Action, enter},
    samples,
    session::{LIMIT, Process, SW, wait_for},
    status,
};
use rustix::{
    pty::{OpenptFlags, ioctl_tiocgptpeer, openpt, unlockpt},
    termios::{Winsize, tcgetwinsize, tcsetwinsize},
};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, IsTerminal, Read},
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

pub(super) fn payload() {
    if io::stdin().is_terminal() {
        let dimensions = || {
            let size = tcgetwinsize(io::stdin()).unwrap();
            (size.ws_row, size.ws_col)
        };
        assert_eq!(dimensions(), (24, 80));
        println!("SSH_PTY_READY");
        wait_for("remote PTY resize", || dimensions() == (40, 120));
    }
    println!("SSH_AUTHENTICATED");
}

fn resize() {
    let flags = OpenptFlags::RDWR | OpenptFlags::CLOEXEC | OpenptFlags::NOCTTY;
    let master = openpt(flags).unwrap();
    unlockpt(&master).unwrap();
    let input = ioctl_tiocgptpeer(&master, flags).unwrap();
    let set_size = |ws_row, ws_col| {
        tcsetwinsize(
            &master,
            Winsize {
                ws_row,
                ws_col,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )
        .unwrap()
    };
    set_size(24, 80);
    let (reader, output) = UnixStream::pair().unwrap();
    reader.set_read_timeout(Some(LIMIT)).unwrap();
    let mut child = Process(
        Command::new(format!("{SW}/keyveil-ssh"))
            .arg("fixture@loop")
            .stdin(input)
            .stdout(OwnedFd::from(output))
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut lines = BufReader::new(reader).lines();
    assert!(lines.any(|line| line.unwrap() == "SSH_PTY_READY"));
    set_size(40, 120);
    assert!(child.wait("interactive SSH").success());
    assert!(lines.any(|line| line.unwrap() == "SSH_AUTHENTICATED"));
}

pub(super) fn seed() {
    let output = Command::new(format!("{SW}/ssh-keygen"))
        .args([
            "-q",
            "-t",
            "ed25519",
            "-f",
            "/var/lib/keyveil-ssh/keys/main",
            "-N",
            samples::FIRST,
            "-C",
            "fixture",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let host = fs::read_to_string("/etc/ssh/ssh_host_ed25519_key.pub").unwrap();
    assert!(host.starts_with("ssh-ed25519 "));
    fs::write(
        "/var/lib/keyveil-ssh/known_hosts",
        format!("[127.0.0.1]:2222 {host}"),
    )
    .unwrap();
    println!("SSH_SEEDED");
}

fn run(program: &str, args: &[&str], action: Option<Action>, ok: bool) -> Vec<u8> {
    let mut child = Process(
        Command::new(format!("{SW}/{program}"))
            .args(args)
            .env("SSH_ASKPASS", "/nonexistent")
            .env("SSH_AUTH_SOCK", "/nonexistent")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    if let Some(action) = action {
        wait_for("SSH dialog", || {
            assert!(
                child.0.try_wait().unwrap().is_none(),
                "operation ended before prompt"
            );
            status()["kind"] == "Interaction"
        });
        if args.last() == Some(&"request") {
            assert!(
                !std::path::Path::new("request.sig").exists(),
                "premature signature file"
            );
        }
        enter(action, samples::FIRST);
        if action == Action::Disconnect {
            child.0.kill().unwrap();
        }
    } else {
        wait_for("noninteractive SSH operation", || {
            assert_ne!(status()["kind"], "Interaction");
            child.0.try_wait().unwrap().is_some()
        });
    }
    let result = child.wait("SSH");
    let mut output = Vec::new();
    let mut errors = Vec::new();
    child
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut output)
        .unwrap();
    child
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_end(&mut errors)
        .unwrap();
    assert!(samples::clean(&output) && samples::clean(&errors));
    if action == Some(Action::Lock) {
        assert!(
            Command::new(format!("{SW}/loginctl"))
                .args(["unlock-session", &env::var("XDG_SESSION_ID").unwrap()])
                .status()
                .unwrap()
                .success()
        );
    }
    assert_eq!(result.success(), ok, "unexpected result for {program}");
    if !ok {
        assert!(output.is_empty());
    }
    thread::sleep(Duration::from_millis(200));
    wait_for("idle after SSH", || status()["state"] == "idle");
    output
}

pub(super) fn test() {
    assert_eq!(
        UnixStream::connect("/run/keyveil-ssh/agent.sock")
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert!(fs::read("/var/lib/keyveil-ssh/keys/main").is_err());
    run("keyveil-ssh", &["outside"], None, false);
    run("keyveil-ssh", &["untrusted"], None, false);
    run("keyveil-ssh", &["-p", "2223", "loop"], None, false);
    run("keyveil-ssh-add", &["other"], None, false);
    run("keyveil-ssh-askpass", &["Password:"], None, false);
    println!("SSH_PRIVATE");
    let login = ["-T", "fixture@loop"];
    run("keyveil-ssh", &login, Some(Action::Cancel), false);
    println!("SSH_CANCEL");
    let response = run("keyveil-ssh", &login, Some(Action::Submit), true);
    assert!(response == b"SSH_AUTHENTICATED\n");
    println!("SSH_LOGIN");
    let public = fs::read_to_string("/run/keyveil-public/fixture").unwrap();
    let derived = run(
        "keyveil-ssh-keygen",
        &["-y", "-f", "main"],
        Some(Action::Submit),
        true,
    );
    assert!(
        String::from_utf8(derived)
            .unwrap()
            .split_whitespace()
            .take(2)
            .eq(public.split_whitespace().take(2))
    );
    println!("SSH_PUBLIC");
    run("keyveil-ssh-add", &["main"], Some(Action::Lock), false);
    run("keyveil-ssh-add", &["-T", "main"], None, false);
    run(
        "keyveil-ssh-add",
        &["main"],
        Some(Action::Disconnect),
        false,
    );
    run("keyveil-ssh-add", &["-T", "main"], None, false);
    println!("SSH_WITHDRAWN");
    run("keyveil-ssh-add", &["main"], Some(Action::Submit), true);
    run("keyveil-ssh-add", &["-T", "main"], None, true);
    let response = run("keyveil-ssh", &login, None, true);
    assert!(response == b"SSH_AUTHENTICATED\n");
    println!("SSH_AGENT");
    resize();
    println!("SSH_RESIZED");
    fs::write(
        "allowed_signers",
        format!("fixture@example.invalid {public}"),
    )
    .unwrap();
    run("git", &["init", "-q"], None, true);
    for (k, v) in [
        ("user.name", "fixture"),
        ("user.email", "fixture@example.invalid"),
        ("gpg.format", "ssh"),
        ("gpg.ssh.program", &format!("{SW}/keyveil-ssh-keygen")),
        ("user.signingkey", "main"),
        ("gpg.ssh.allowedSignersFile", "allowed_signers"),
    ] {
        run("git", &["config", k, v], None, true);
    }
    let sign = ["commit", "--allow-empty", "-S", "-m", "fixture"];
    run("git", &sign, None, true);
    run("git", &["verify-commit", "HEAD"], None, true);
    println!("SSH_SIGN_CACHED");
    run("keyveil-ssh-add", &["-d", "main"], None, true);
    run("keyveil-ssh-add", &["-T", "main"], None, false);
    let before = run("git", &["rev-parse", "HEAD"], None, true);
    fs::write("request", b"fixture").unwrap();
    let file = ["-Y", "sign", "-n", "git", "-f", "main", "request"];
    run("keyveil-ssh-keygen", &file, Some(Action::Cancel), false);
    assert!(!std::path::Path::new("request.sig").exists());
    fs::write("request.sig", b"untouched").unwrap();
    run("keyveil-ssh-keygen", &file, None, false);
    assert!(fs::read("request.sig").unwrap() == b"untouched");
    run("git", &sign, Some(Action::Cancel), false);
    assert!(before == run("git", &["rev-parse", "HEAD"], None, true));
    run("git", &sign, Some(Action::Submit), true);
    run("git", &["verify-commit", "HEAD"], None, true);
    println!("SSH_SIGN");
}
