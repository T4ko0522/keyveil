//! Only the disposable microVM may execute this probe's process modes.
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

mod approval;
const ROOT: &str = "/run/keyveil-ssh";
const ACCOUNT: &str = "keyveil-ssh";
// Public fixture password, valid only in the disposable guest.
const PASSWORD: &[u8] = b"keyveil-ssh-fixture\n";
const SW: &str = "/run/current-system/sw/bin";
const SUDO: &str = "/run/wrappers/bin/sudo";

fn valid_guest(marker: &str, hostname: &str) -> bool {
    marker == "keyveil-test-v1\n" && hostname.trim_end() == "keyveil-test"
}

fn main() {
    assert!(valid_guest(
        &fs::read_to_string("/etc/keyveil-microvm-test").unwrap(),
        &fs::read_to_string("/proc/sys/kernel/hostname").unwrap(),
    ));
    let args = env::args().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [mode] if mode == "prepare" || mode == "prepare-approval" || mode == "prepare-product" => {
            prepare(mode == "prepare-approval");
            if mode == "prepare-product" {
                prepare_product();
            }
        }
        [mode] if mode == "run" => observe(),
        [mode] if mode == "approval" => approval::observe(),
        [mode, case] if mode == "challenge" => approval::challenge(case),
        [mode, case] if mode == "remote" => remote(case),
        [mode, case] if mode == "payload" => payload(case),
        _ => panic!("expected prepare, run, remote CASE, or payload CASE"),
    }
}

fn executable(name: &str) -> PathBuf {
    Path::new(SW).join(name)
}

fn uid() -> u32 {
    let output = Command::new(executable("id")).arg("-u").output().unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

fn success(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "process failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn prepare(approval: bool) {
    assert_eq!(uid(), 0);
    fs::create_dir_all(ROOT).unwrap();
    fs::set_permissions(ROOT, fs::Permissions::from_mode(0o755)).unwrap();
    let receipts = Path::new(ROOT).join("receipts");
    fs::create_dir(&receipts).unwrap();
    fs::set_permissions(&receipts, fs::Permissions::from_mode(0o755)).unwrap();
    success(
        Command::new(executable("chown"))
            .arg(ACCOUNT)
            .arg(&receipts)
            .output()
            .unwrap(),
    );
    for name in ["host", "identity"]
        .into_iter()
        .chain(approval.then_some("alternate"))
    {
        let path = Path::new(ROOT).join(name);
        assert!(!path.exists(), "requires fresh runtime keys");
        success(
            Command::new(executable("ssh-keygen"))
                .args(["-q", "-t", "ed25519", "-N", "", "-f"])
                .arg(path)
                .output()
                .unwrap(),
        );
    }
    success(
        Command::new(executable("chown"))
            .args([ACCOUNT, &format!("{ROOT}/identity")])
            .output()
            .unwrap(),
    );
    let host = fs::read_to_string(format!("{ROOT}/host.pub")).unwrap();
    let mut known = format!("[127.0.0.1]:2222 {host}");
    if approval {
        let other = fs::read_to_string(format!("{ROOT}/alternate.pub")).unwrap();
        assert_ne!(host, other);
        known.push_str(&format!("[127.0.0.1]:2223 {other}"));
    }
    fs::write(format!("{ROOT}/known_hosts"), known).unwrap();
    fs::write(format!("{ROOT}/empty_hosts"), b"").unwrap();
    println!("KEYVEIL_SSH prepared=true");
}

fn prepare_product() {
    let dir = Path::new("/home/fixture/.ssh");
    fs::create_dir_all(dir).unwrap();
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::copy(format!("{ROOT}/identity"), dir.join("id_ed25519")).unwrap();
    fs::set_permissions(dir.join("id_ed25519"), fs::Permissions::from_mode(0o600)).unwrap();
    fs::copy(format!("{ROOT}/known_hosts"), dir.join("known_hosts")).unwrap();
    success(
        Command::new(executable("chown"))
            .args(["-R", "fixture:fixture", "/home/fixture/.ssh"])
            .output()
            .unwrap(),
    );
}

fn ssh(case: &str, trusted: bool) -> Command {
    assert_eq!(uid(), 0);
    let mut command = Command::new(executable("runuser"));
    command
        .args(["-u", ACCOUNT, "--"])
        .arg(executable("ssh"))
        .args(["-F", "/dev/null", "-T", "-p", "2222", "-i"])
        .arg(format!("{ROOT}/identity"))
        .args([
            "-o",
            "IdentitiesOnly=yes",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "GlobalKnownHostsFile=/dev/null",
            "-o",
        ])
        .arg(format!(
            "UserKnownHostsFile={ROOT}/{}",
            if trusted {
                "known_hosts"
            } else {
                "empty_hosts"
            }
        ))
        .args([
            "-o",
            "ControlMaster=no",
            "-o",
            "ConnectionAttempts=1",
            "-o",
            "ConnectTimeout=3",
            "127.0.0.1",
        ])
        .arg(format!(
            "{} remote {case}",
            env::current_exe().unwrap().display()
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn bounded(mut child: Child) -> Output {
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(15) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("SSH fixture timed out");
        }
        thread::sleep(Duration::from_millis(20));
    }
    child.wait_with_output().unwrap()
}

fn wait_file(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "missing fixture event {}",
            path.display()
        );
        thread::sleep(Duration::from_millis(20));
    }
}

fn observe() {
    assert_eq!(uid(), 0);
    let rejected = bounded(ssh("host-key-denied", false).spawn().unwrap());
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("Host key verification failed"));
    assert!(!Path::new(ROOT).join("host-key-denied").exists());
    println!("KEYVEIL_SSH host_key_denied=true executed=false");

    let output = bounded(ssh("authentication", true).spawn().unwrap());
    let output = String::from_utf8(success(output)).unwrap();
    for marker in [
        "pam_denied=true",
        "pam_success=true",
        "cache_reused=true",
        "cache_invalidated=true",
    ] {
        assert!(
            output
                .lines()
                .any(|line| line == format!("KEYVEIL_SSH {marker}")),
            "missing {marker}"
        );
        println!("KEYVEIL_SSH {marker}");
    }

    let mut before_command = ssh("before", true);
    before_command.process_group(0);
    let before = before_command.spawn().unwrap();
    wait_file(Path::new("/home/keyveil-ssh/before-ready"));
    disconnect(&before);
    assert!(!bounded(before).status.success());
    wait_file(Path::new("/home/keyveil-ssh/before-cancelled"));
    assert!(!Path::new(ROOT).join("before").exists());
    println!("KEYVEIL_SSH before_commit_disconnect=true executed=false");

    let mut command = ssh("after", true);
    command.process_group(0);
    let after = command.spawn().unwrap();
    wait_file(&Path::new(ROOT).join("long-started"));
    let pid: u32 = fs::read_to_string(Path::new(ROOT).join("long-pid"))
        .unwrap()
        .parse()
        .unwrap();
    disconnect(&after);
    assert!(!bounded(after).status.success());
    // Closing SSH does not itself prove whether the remote operation stopped.
    thread::sleep(Duration::from_millis(300));
    let still_running = process_running(pid);
    println!(
        "KEYVEIL_SSH after_start_disconnect=true outcome=unknown remote_alive={still_running}"
    );
    if still_running {
        let _ = Command::new(executable("kill"))
            .args(["-TERM", &pid.to_string()])
            .output()
            .unwrap();
    }
    let cleanup_started = Instant::now();
    while process_running(pid) {
        assert!(
            cleanup_started.elapsed() < Duration::from_secs(5),
            "remote payload did not stop"
        );
        thread::sleep(Duration::from_millis(20));
    }
    println!("KEYVEIL_SSH cleanup_stopped=true");
    assert!(!Path::new(ROOT).join("long-finished").exists());

    let output = bounded(ssh("reconnect", true).spawn().unwrap());
    success(output);
    assert_eq!(
        fs::read_to_string(Path::new(ROOT).join("long-started")).unwrap(),
        "started\n"
    );
    assert!(!Path::new(ROOT).join("long-finished").exists());
    println!("KEYVEIL_SSH reconnect_observation=true replayed=false");
    println!("KEYVEIL_SSH_SUCCESS");
}

fn running_state(status: &str) -> bool {
    let state = status
        .lines()
        .find_map(|line| line.strip_prefix("State:"))
        .and_then(|line| line.split_whitespace().next())
        .expect("missing process state");
    !matches!(state, "Z" | "X" | "x")
}

fn process_running(pid: u32) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/status")) {
        Ok(status) => running_state(&status),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => panic!("cannot inspect payload state: {error}"),
    }
}

fn disconnect(client: &Child) {
    success(
        Command::new(executable("kill"))
            .args(["-TERM", "--", &format!("-{}", client.id())])
            .output()
            .unwrap(),
    );
}

fn sudo(case: &str, password: Option<&[u8]>, invalidate: bool) -> Output {
    assert_ne!(uid(), 0);
    if invalidate {
        success(Command::new(SUDO).arg("-K").output().unwrap());
    }
    let mut command = Command::new(SUDO);
    command
        .args(if password.is_some() {
            ["-S", "-p", ""]
        } else {
            ["-n", "-p", ""]
        })
        .arg("--")
        .arg(env::current_exe().unwrap())
        .args(["payload", case])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    if let Some(password) = password {
        child.stdin.take().unwrap().write_all(password).unwrap();
    }
    drop(child.stdin.take());
    bounded(child)
}

fn remote(case: &str) {
    assert_ne!(uid(), 0);
    match case {
        "authentication" => {
            assert!(
                !sudo("denied", Some(b"incorrect-fixture\n"), true)
                    .status
                    .success()
            );
            assert!(!Path::new(ROOT).join("denied").exists());
            assert!(!sudo("denied", None, false).status.success());
            println!("KEYVEIL_SSH pam_denied=true");
            let output =
                String::from_utf8(success(sudo("authenticated", Some(PASSWORD), true))).unwrap();
            assert_eq!(output.trim(), "uid=0");
            println!("KEYVEIL_SSH pam_success=true");
            success(sudo("cached", None, false));
            println!("KEYVEIL_SSH cache_reused=true");
            success(Command::new(SUDO).arg("-K").output().unwrap());
            assert!(!sudo("invalidated", None, false).status.success());
            assert!(!Path::new(ROOT).join("invalidated").exists());
            println!("KEYVEIL_SSH cache_invalidated=true");
        }
        "before" => {
            fs::write("/home/keyveil-ssh/before-ready", b"ready").unwrap();
            let mut commit = [0];
            if std::io::stdin().read(&mut commit).unwrap() == 1 && commit == [1] {
                success(sudo("before", Some(PASSWORD), true));
            } else {
                fs::write("/home/keyveil-ssh/before-cancelled", b"cancelled").unwrap();
            }
        }
        "after" => {
            // Authenticate before the long operation, keeping all credentials local.
            success(sudo("primed", Some(PASSWORD), true));
            success(sudo("long", None, false));
        }
        "reconnect" => {
            assert!(Path::new("/home/keyveil-ssh/before-cancelled").exists());
            assert!(!Path::new(ROOT).join("before").exists());
            assert_eq!(
                fs::read_to_string(Path::new(ROOT).join("long-started")).unwrap(),
                "started\n"
            );
        }
        "host-key-denied" => {
            success(sudo(case, Some(PASSWORD), true));
        }
        _ => panic!("unknown remote case"),
    }
}

fn payload(case: &str) {
    assert_eq!(uid(), 0);
    if approval::CASES.contains(&case) {
        assert_eq!(env::current_dir().unwrap(), Path::new("/home/keyveil-ssh"));
        fs::File::create_new(Path::new(ROOT).join(case))
            .unwrap()
            .write_all(b"uid=0\n")
            .unwrap();
        if case == "after-start" {
            thread::sleep(Duration::from_secs(2));
            fs::write(Path::new(ROOT).join("after-finished"), b"finished").unwrap();
        }
        println!("uid=0");
        return;
    }
    assert!(matches!(
        case,
        "denied"
            | "authenticated"
            | "cached"
            | "invalidated"
            | "primed"
            | "long"
            | "before"
            | "host-key-denied"
    ));
    if case == "long" {
        fs::write(
            Path::new(ROOT).join("long-pid"),
            std::process::id().to_string(),
        )
        .unwrap();
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(Path::new(ROOT).join("long-started"))
            .unwrap()
            .write_all(b"started\n")
            .unwrap();
        thread::sleep(Duration::from_secs(30));
        fs::write(Path::new(ROOT).join("long-finished"), b"finished\n").unwrap();
    } else {
        fs::write(Path::new(ROOT).join(case), b"uid=0\n").unwrap();
        println!("uid=0");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_identity_requires_both_marker_and_hostname() {
        assert!(valid_guest("keyveil-test-v1\n", "keyveil-test\n"));
        assert!(!valid_guest("", "keyveil-test\n"));
        assert!(!valid_guest("keyveil-test-v1\n", "host\n"));
    }

    #[test]
    fn stopped_payload_excludes_zombies_and_dead_tasks() {
        for state in ["R", "S", "D", "T", "t", "I"] {
            assert!(running_state(&format!(
                "Name:\tfixture\nState:\t{state} (fixture)\n"
            )));
        }
        for state in ["Z", "X", "x"] {
            assert!(!running_state(&format!(
                "Name:\tfixture\nState:\t{state} (fixture)\n"
            )));
        }
    }

    #[test]
    #[should_panic(expected = "missing process state")]
    fn missing_state_cannot_confirm_payload_cleanup() {
        running_state("Name:\tfixture\n");
    }
}
