//! Use the actual managed credential binaries in an isolated login session.
use super::{
    input::{Action, enter},
    origin::{self, MESSAGE},
    samples,
    session::{Process, SW, wait_for},
    status,
};
use std::{
    env, fs,
    io::{Read, Write},
    process::{Command, Output, Stdio},
    thread,
    time::Duration,
};

fn checked(program: &str, args: &[&str]) -> Output {
    let output = Command::new(format!("{SW}/{program}"))
        .args(args)
        .output()
        .unwrap();
    assert!(samples::clean(&output.stderr) && samples::clean(&output.stdout));
    assert!(output.status.success(), "failed {program}");
    output
}

fn idle() {
    wait_for("idle", || status()["state"] == "idle");
    // systemd removes the previous Accept=yes instance after the client
    // received its exit status. Don't overlap two operations in this test.
    thread::sleep(Duration::from_millis(250));
}

fn run(args: &[&str], action: Option<Action>) -> Vec<u8> {
    let mut child = Process(
        Command::new(format!("{SW}/keyveil-gpg"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    if args[0] != "--decrypt" {
        child.0.stdin.take().unwrap().write_all(MESSAGE).unwrap();
    }
    if let Some(action) = action {
        wait_for("managed dialog", || {
            if let Some(code) = child.0.try_wait().unwrap() {
                if code.success() {
                    panic!("unexpected cache");
                }
                panic!("operation stopped");
            }
            let state = status();
            state["state"] == "active" && state["kind"] == "Interaction"
        });
        enter(
            action,
            if args[0] == "--decrypt" {
                samples::NEXT
            } else {
                samples::FIRST
            },
        );
        if action == Action::Disconnect {
            child.0.kill().unwrap();
        }
    } else {
        wait_for("cached signature", || {
            assert_ne!(status()["kind"], "Interaction");
            child.0.try_wait().unwrap().is_some()
        });
    }
    let result = child.wait("GPG");
    let mut product = Vec::new();
    let mut diagnostics = Vec::new();
    child
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut product)
        .unwrap();
    child
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_end(&mut diagnostics)
        .unwrap();
    assert!(samples::clean(&product) && samples::clean(&diagnostics));
    assert!(!String::from_utf8_lossy(&diagnostics).contains("PINENTRY_LAUNCHED"));
    if matches!(action, Some(Action::Lock)) {
        checked(
            "loginctl",
            &["unlock-session", &env::var("XDG_SESSION_ID").unwrap()],
        );
    }
    if matches!(
        action,
        Some(Action::Cancel | Action::Lock | Action::Disconnect)
    ) {
        assert!(!result.success() && product.is_empty());
    } else {
        assert!(result.success() && !product.is_empty());
    }
    idle();
    product
}

fn touch(args: &[&str]) {
    use std::{
        io::{BufRead, BufReader},
        os::unix::net::UnixListener,
        sync::mpsc,
    };
    let path = std::path::PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap())
        .join("yubikey-touch-detector.socket");
    let listener = UnixListener::bind(path).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut detector = None;
    wait_for("detector", || {
        detector = listener.accept().ok();
        detector.is_some()
    });
    let (mut detector, _) = detector.unwrap();
    let mut child = Process(
        Command::new(format!("{SW}/keyveil-gpg"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut input = child.0.stdin.take().unwrap();
    let stderr = child.0.stderr.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let trace = thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            let line = line.unwrap();
            assert!(samples::clean(line.as_bytes()));
            if line.starts_with("[GNUPG:] BEGIN_SIGNING ") {
                tx.send("begin").unwrap();
            }
            if line.starts_with("[GNUPG:] SIG_CREATED ") {
                tx.send("created").unwrap();
            }
        }
    });
    input.write_all(MESSAGE).unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), "begin");
    thread::sleep(Duration::from_millis(230));
    detector.write_all(b"GPG_1").unwrap();
    wait_for("touch", || status()["kind"] == "Touch");
    detector.write_all(b"GPG_0").unwrap();
    thread::sleep(Duration::from_millis(350));
    assert!(child.0.try_wait().unwrap().is_none() && rx.try_recv().is_err());
    assert_eq!(status()["kind"], "Touch");
    drop(input);
    assert!(child.wait("sign after touch hint").success());
    trace.join().unwrap();
    assert_eq!(rx.try_recv().unwrap(), "created");
    let mut product = Vec::new();
    child
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut product)
        .unwrap();
    fs::write("hint.asc", product).unwrap();
    checked("keyveil-gpg", &["--verify", "hint.asc", "message"]);
    idle();
    println!("GPG_TOUCH");
}

pub(super) fn test() {
    origin::private();
    checked(
        "gpg",
        &["--batch", "--import", "/run/keyveil-sample/public"],
    );
    let list = checked("gpg", &["--with-colons", "--list-keys"]);
    let text = String::from_utf8(list.stdout).unwrap();
    let key = text
        .lines()
        .find(|s| s.starts_with("fpr:"))
        .unwrap()
        .split(':')
        .nth(9)
        .unwrap();
    assert!(key.len() >= 40 && key.bytes().all(|b| b.is_ascii_hexdigit()));
    let sign = ["--status-fd=2", "-bsau", key];
    for (action, event) in [
        (Action::Cancel, "GPG_CANCEL"),
        (Action::Disconnect, "GPG_DISCONNECT"),
        (Action::Lock, "GPG_LOCK"),
    ] {
        run(&sign, Some(action));
        println!("{event}");
    }
    fs::write("message", MESSAGE).unwrap();
    for (action, event) in [(Some(Action::Submit), "GPG_SIGN"), (None, "GPG_CACHE")] {
        fs::write("message.asc", run(&sign, action)).unwrap();
        checked("keyveil-gpg", &["--verify", "message.asc", "message"]);
        println!("{event}");
    }
    checked("git", &["init", "-q"]);
    checked(
        "git",
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            &format!("user.signingkey={key}"),
            "-c",
            &format!("gpg.openpgp.program={SW}/keyveil-gpg"),
            "commit",
            "--allow-empty",
            "-S",
            "-m",
            "fixture",
        ],
    );
    checked(
        "git",
        &[
            "-c",
            &format!("gpg.openpgp.program={SW}/keyveil-gpg"),
            "verify-commit",
            "HEAD",
        ],
    );
    println!("GPG_GIT");
    idle();
    touch(&sign);
    let plain = run(
        &["--decrypt", "/run/keyveil-sample/cipher"],
        Some(Action::Submit),
    );
    assert!(plain == MESSAGE);
    println!("GPG_DECRYPT");
}
