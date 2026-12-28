//! Exercise password authentication with the guest's real sudo and PAM.
use super::{OBSERVE, Process, SW, WORK, samples, secrets::input, status, wait_for};
use std::{
    env, fs,
    io::Read,
    path::Path,
    process::{Command, ExitStatus, Stdio},
    thread,
    time::Duration,
};

pub(super) fn prompt(child: &mut Process, previous: Option<u32>) -> u32 {
    let mut helper = None;
    wait_for("sudo password prompt", || {
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "sudo exited before input"
        );
        helper = fs::read_dir("/proc").unwrap().flatten().find_map(|entry| {
            let pid = entry.file_name().to_str()?.parse::<u32>().ok()?;
            // Linux truncates the executable name in comm to fifteen bytes.
            (Some(pid) != previous
                && matches!(
                    fs::read_to_string(entry.path().join("comm")).ok()?.trim(),
                    "keyveil-ai-askp" | ".keyveil-ai-ask"
                ))
            .then_some(pid)
        });
        helper.is_some() && status()["kind"] == "AgentSudo"
    });
    helper.unwrap()
}

pub(super) fn enter(display: &Path, text: &str, submit: bool) {
    // The helper may have started before its request has been rendered.
    thread::sleep(Duration::from_millis(500));
    let key = input::keyboard_at(display);
    assert!(
        Command::new(format!("{SW}/keyveil"))
            .arg("focus")
            .status()
            .unwrap()
            .success()
    );
    thread::sleep(Duration::from_millis(750));
    let before = prompt_pixels(display);
    for digit in text.bytes() {
        assert!(digit.is_ascii_digit());
        key(if digit == b'0' {
            11
        } else {
            u32::from(digit - b'1') + 2
        });
    }
    wait_for("password field change", || {
        prompt_pixels(display) > before + 20
    });
    key(if submit { 28 } else { 1 });
}

fn prompt_pixels(display: &Path) -> usize {
    let pixels = input::screen(Some(display));
    let rows = pixels.as_chunks::<3>().0.as_chunks::<1280>().0;
    rows[65..400]
        .iter()
        .flat_map(|row| &row[354..630])
        .filter(|p| p[0] > 170)
        .count()
}

fn launch(id: &str) -> Process {
    assert_eq!(status()["state"], "idle");
    Process(
        Command::new(format!("{SW}/keyveil"))
            .args([
                "sudo",
                "--impact",
                id,
                "--",
                &format!("{SW}/keyveil-vm-probe"),
                "payload",
                id,
                "ok",
                "",
                "a b",
                "c\nd",
                "\"quoted\"",
            ])
            .current_dir(WORK)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    )
}

fn completed(mut child: Process, id: &str, outcome: &str) -> ExitStatus {
    let success = outcome == "success";
    let result = child.wait(id);
    for output in [
        child
            .0
            .stdout
            .take()
            .map(|fd| Box::new(fd) as Box<dyn Read>),
        child
            .0
            .stderr
            .take()
            .map(|fd| Box::new(fd) as Box<dyn Read>),
    ] {
        let mut bytes = Vec::new();
        output.unwrap().read_to_end(&mut bytes).unwrap();
        assert!(samples::clean(&bytes), "input reached command output");
    }
    let started = Path::new(OBSERVE).join(format!("{id}.started")).exists();
    let finished = Path::new(OBSERVE).join(format!("{id}.finished")).exists();
    wait_for("return to idle", || status()["state"] == "idle");
    let history = fs::read("/home/fixture/.local/state/keyveil/audit.jsonl").unwrap();
    assert!(samples::clean(&history), "input reached request history");
    let rows: Vec<_> = std::str::from_utf8(&history)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|row| row["impact"] == id)
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["id"], rows[1]["id"]);
    assert_eq!(rows[1]["event"]["stage"], "finished");
    assert_eq!(
        result.success(),
        success,
        "sudo exit {result}; payload started={started}, finished={finished}"
    );
    assert_eq!(started, success);
    assert_eq!(finished, success);
    assert_eq!(rows[1]["event"]["result"], outcome);
    if success {
        assert_eq!(rows[1]["event"]["exit_code"], 0);
    }
    result
}

fn configure(original: &str, mode: &str) {
    assert!(!original.contains("[agent_sudo]"));
    fs::write(
        "/home/fixture/.config/keyveil/config.toml",
        format!("{original}\n[agent_sudo]\nauth_mode = \"{mode}\"\n"),
    )
    .unwrap();
    let mut reload = Process(
        Command::new(format!("{SW}/keyveil"))
            .arg("reload")
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    assert!(reload.wait("authentication mode reload").success());
    wait_for("return to idle", || status()["state"] == "idle");
}

fn successful_password(display: &Path, id: &str) {
    let mut child = launch(id);
    prompt(&mut child, None);
    enter(display, samples::FIRST, true);
    assert_eq!(completed(child, id, "success").code(), Some(0));
}

pub(super) fn run() {
    let display = env::var_os("WAYLAND_DISPLAY").unwrap();
    let display = Path::new(&display);
    successful_password(display, "password-success");
    println!("AI_PASSWORD_SUCCESS");

    let original = fs::read_to_string("/home/fixture/.config/keyveil/config.toml").unwrap();
    configure(&original, "yubikey");
    completed(
        launch("yubikey-password-rejected"),
        "yubikey-password-rejected",
        "failed",
    );
    println!("AI_YUBIKEY_PASSWORD_REJECTED");

    configure(&original, "password");
    let mut child = launch("password-retry");
    let previous = prompt(&mut child, None);
    enter(display, samples::NEXT, true);
    prompt(&mut child, Some(previous));
    enter(display, samples::FIRST, true);
    assert_eq!(
        completed(child, "password-retry", "success").code(),
        Some(0)
    );
    println!("AI_PASSWORD_RETRIED");

    let mut child = launch("password-cancel");
    prompt(&mut child, None);
    enter(display, samples::FIRST, false);
    completed(child, "password-cancel", "cancelled");
    println!("AI_PASSWORD_CANCELLED");

    // These modes describe the expected authentication UI. The guest's
    // unchanged password-only PAM stack still makes the authentication decision.
    for (mode, id, marker) in [
        (
            "either",
            "either-password-success",
            "AI_EITHER_PASSWORD_SUCCESS",
        ),
        ("both", "both-password-success", "AI_BOTH_PASSWORD_SUCCESS"),
    ] {
        configure(&original, mode);
        successful_password(display, id);
        println!("{marker}");
    }
}

pub(super) fn logs() {
    let output = Command::new(format!("{SW}/journalctl"))
        .args(["--boot", "--no-pager", "--quiet", "--output=cat"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(
        samples::clean(&output.stdout),
        "input reached the guest journal"
    );
    println!("AI_PASSWORD_LOGS_CLEAN");
}
