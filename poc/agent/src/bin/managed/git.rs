//! Actual Git client, verified TLS and an authenticated git-http-backend.
//! The guest has no interfaces other than loopback.
use super::{
    input::{Action, enter},
    samples,
    session::{LIMIT, Process, SW, wait_for},
    snapshot, status,
};
use keyveil_daemon::{Kind, State, Status, StatusClient};
use std::{
    env, fs,
    io::{Read, Write},
    net::TcpStream,
    process::{Command, Stdio},
};

const URL: &str = "https://127.0.0.1:8443/test.git";
const REWRITE: &str = "url.keyveil::https://.insteadOf=https://";

fn username_submitted(s: &Status) -> bool {
    s.state == State::Active && s.kind == Some(Kind::Notification)
}

#[test]
fn git_password_waits_for_the_username_handoff_even_if_both_prompts_look_new() {
    let snapshot = |state, kind| Status {
        state,
        kind: Some(kind),
        elapsed_ms: 0,
        queued: 0,
    };
    let prompt = snapshot(State::Active, Kind::Interaction);
    let handoff = snapshot(State::Active, Kind::Notification);
    assert!(!username_submitted(&prompt));
    assert!(!username_submitted(&snapshot(
        State::Revoked,
        Kind::Interaction
    )));
    assert!(username_submitted(&handoff));
}

fn git() -> Command {
    Command::new(format!("{SW}/git"))
}

pub(super) fn seed() {
    let openssl = || Command::new(format!("{SW}/openssl"));
    let cert = openssl()
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
            "key",
            "-out",
            "cert",
            "-subj",
            "/CN=fixture",
            "-addext",
            "subjectAltName=IP:127.0.0.1",
            "-days",
            "1",
        ])
        .output()
        .unwrap();
    assert!(cert.status.success());
    let mut passwd = openssl()
        .args(["passwd", "-apr1", "-stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    writeln!(passwd.stdin.take().unwrap(), "{}", samples::NEXT).unwrap();
    let hash = passwd.wait_with_output().unwrap();
    assert!(hash.status.success());
    fs::write(
        "users",
        format!(
            "{}:{}",
            samples::FIRST,
            String::from_utf8(hash.stdout).unwrap()
        ),
    )
    .unwrap();
    let setup = |args: &[&str]| assert!(git().args(args).output().unwrap().status.success());
    setup(&["init", "-q", "-b", "main", "seed"]);
    fs::write("seed/sample", "before").unwrap();
    setup(&["-C", "seed", "add", "sample"]);
    setup(&[
        "-C",
        "seed",
        "-c",
        "user.name=fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "-qm",
        "initial",
    ]);
    setup(&["clone", "--bare", "-q", "seed", "test.git"]);
    setup(&["-C", "test.git", "config", "receive.denyDeletes", "true"]);
    setup(&["-C", "test.git", "config", "http.receivepack", "true"]);
    println!("GIT_SEEDED");
}

fn run(args: &[&str], action: Option<Action>, expected: bool) -> Vec<u8> {
    let mut child = Process(
        git()
            .args([
                "-c",
                REWRITE,
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=fixture@example.invalid",
            ])
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "/nonexistent")
            .env("GIT_SSL_CAINFO", "/nonexistent")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    if let Some(action) = action {
        // Username and password can have identical public snapshots. Observe
        // the brief notification between them, even if the next prompt is ready.
        let mut changes = StatusClient::connect(&snapshot::socket(), true).unwrap();
        let socket = changes.shutdown_handle().unwrap();
        let mut expect = |stage: &str, matches: fn(&Status) -> bool| {
            wait_for(stage, || {
                assert!(
                    child.0.try_wait().unwrap().is_none(),
                    "Git ended before {stage}"
                );
                socket.set_read_timeout(Some(LIMIT)).unwrap();
                let s = changes.read().unwrap();
                assert!(!matches!(s.state, State::Revoked | State::Locked));
                matches(&s)
            });
        };
        let prompt = |s: &Status| s.state == State::Active && s.kind == Some(Kind::Interaction);
        expect("Git username", prompt);
        enter(Action::Submit, samples::FIRST);
        expect("Git username submission", username_submitted);
        expect("Git password", prompt);
        enter(action, samples::NEXT);
        if action == Action::Disconnect {
            child.0.kill().unwrap();
        }
    } else {
        wait_for("no Git dialog", || {
            assert_ne!(status()["kind"], "Interaction");
            child.0.try_wait().unwrap().is_some()
        });
    }
    let exit = child.wait("Git");
    if action == Some(Action::Disconnect) {
        // The pack helper must not keep an input panel alive after Git dies.
        wait_for("discard disconnected Git request", || {
            status()["state"] == "idle"
        });
    }
    let mut out = Vec::new();
    let mut err = Vec::new();
    child
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut out)
        .unwrap();
    child
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_end(&mut err)
        .unwrap();
    assert!(samples::clean(&out) && samples::clean(&err));
    if action == Some(Action::Lock) {
        assert!(
            Command::new(format!("{SW}/loginctl"))
                .args(["unlock-session", &env::var("XDG_SESSION_ID").unwrap()])
                .status()
                .unwrap()
                .success()
        );
    }
    assert_eq!(exit.success(), expected, "unexpected Git result");
    wait_for("idle after Git", || status()["state"] == "idle");
    out
}

pub(super) fn test() {
    wait_for("loopback TLS server", || {
        TcpStream::connect("127.0.0.1:8443").is_ok()
    });
    assert!(fs::read_dir("/run/keyveil-git").is_err());
    assert!(fs::read_dir("/run/keyveil-test-https").is_err());
    for other in [
        "https://127.0.0.1:8443/other.git",
        "https://127.0.0.1:8443/redirect.git",
        "https://localhost:8443/test.git",
    ] {
        assert!(run(&["ls-remote", other], None, false).is_empty());
    }
    println!("GIT_TARGET");
    run(&["ls-remote", URL], Some(Action::Cancel), false);
    println!("GIT_CANCEL");
    let submit = Some(Action::Submit);
    run(&["clone", "-q", URL, "checkout"], submit, true);
    assert_eq!(fs::read("checkout/sample").unwrap(), b"before");
    println!("GIT_CLONED");
    let rejection = run(
        &[
            "-C",
            "checkout",
            "push",
            "--porcelain",
            "origin",
            ":refs/heads/main",
        ],
        submit,
        false,
    );
    assert!(
        rejection
            .split(|&b| b == b'\n')
            .any(|line| line.starts_with(b"!\t:refs/heads/main\t[remote rejected]")),
        "expected the server to reject the deletion"
    );
    println!("GIT_REJECTED");
    fs::write("checkout/sample", b"after").unwrap();
    run(&["-C", "checkout", "commit", "-qam", "updated"], None, true);
    let push = [
        "-C",
        "checkout",
        "push",
        "-q",
        "origin",
        "main",
        "HEAD:refs/heads/feature@work",
        "HEAD:refs/tags/機能",
    ];
    run(&push, Some(Action::Lock), false);
    println!("GIT_LOCK");
    run(&push, Some(Action::Disconnect), false);
    println!("GIT_DISCONNECT");
    let original = run(&["-C", "checkout", "rev-parse", "HEAD^"], None, true);
    let unchanged = run(&["ls-remote", URL, "refs/heads/main"], submit, true);
    assert!(unchanged.starts_with(original.trim_ascii_end()));
    println!("GIT_WITHDRAWN");
    run(&push, submit, true);
    println!("GIT_PUSHED");
    run(&["-C", "checkout", "fetch", "-q", "origin"], submit, true);
    let remote = run(&["-C", "checkout", "rev-parse", "origin/main"], None, true);
    let local = run(&["-C", "checkout", "rev-parse", "HEAD"], None, true);
    assert!(local == remote);
    let actual = run(&["ls-remote", "--refs", URL], submit, true);
    let actual = String::from_utf8(actual).unwrap();
    let oid = String::from_utf8(local).unwrap();
    for name in [
        "refs/heads/main",
        "refs/heads/feature@work",
        "refs/tags/機能",
    ] {
        let expected = format!("{}\t{name}", oid.trim_end());
        assert!(actual.lines().any(|line| line == expected));
    }
    println!("GIT_FETCHED");
}
