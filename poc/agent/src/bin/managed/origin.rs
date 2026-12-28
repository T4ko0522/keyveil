//! Check the issuer and the actual pipes used by an isolated supervised agent.
use super::{samples, session::SW};
use std::{
    fs,
    io::{self, BufRead, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        net::UnixStream,
    },
    path::Path,
    process::{Command, Output, Stdio},
};

const HOME: &str = "/var/lib/keyveil-gpg";
const OBS: &str = "/run/keyveil-origin-test/observed";
const SEED: &str = "/run/keyveil-origin-test/seed";
const UID: &str = "Keyveil VM <fixture@example.invalid>";
const MESSAGE: &[u8] = b"offline guest\n";

pub(super) fn private() {
    assert_eq!(
        UnixStream::connect(Path::new(HOME).join("S.gpg-agent"))
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    println!("AGENT_PRIVATE");
}

pub(super) fn pinentry() {
    let ppid = fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("PPid:")?.trim().parse::<u32>().ok())
        .unwrap();
    let main = Command::new(format!("{SW}/systemctl"))
        .args([
            "show",
            "--value",
            "-p",
            "MainPID",
            "keyveil-gpg-agent.service",
        ])
        .output()
        .unwrap();
    assert!(main.status.success());
    assert_eq!(
        String::from_utf8(main.stdout).unwrap().trim(),
        ppid.to_string()
    );
    let parent = Path::new("/proc").join(ppid.to_string());
    assert_eq!(
        fs::metadata(parent.join("exe")).unwrap().ino(),
        fs::metadata(format!("{SW}/gpg-agent")).unwrap().ino()
    );
    for n in [0, 1] {
        let pipe = fs::metadata(format!("/proc/self/fd/{n}")).unwrap();
        assert!(pipe.file_type().is_fifo());
        assert!(
            fs::read_dir(parent.join("fd"))
                .unwrap()
                .flatten()
                .filter_map(|f| fs::metadata(f.path()).ok())
                .any(|p| p.ino() == pipe.ino() && p.dev() == pipe.dev())
        );
    }
    let stdout = io::stdout();
    let mut out = stdout.lock();
    writeln!(out, "OK").unwrap();
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        match line.as_str() {
            "BYE" => {
                writeln!(out, "OK").unwrap();
                return;
            }
            "GETINFO pid" => writeln!(out, "D {}", std::process::id()).unwrap(),
            "GETPIN" => {
                fs::write(OBS, std::process::id().to_string()).unwrap();
                writeln!(out, "D {}", samples::FIRST).unwrap();
            }
            _ => (),
        }
        writeln!(out, "OK").unwrap();
        out.flush().unwrap();
    }
}

fn command(home: &str, args: &[&str], input: &[u8]) -> Output {
    let mut command = Command::new(format!("{SW}/gpg"));
    command.args([
        "--no-options",
        "--no-tty",
        "--batch",
        "--homedir",
        home,
        "--status-fd=2",
    ]);
    if home == HOME {
        command.arg("--no-autostart");
    }
    let mut child = command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(samples::clean(&output.stderr));
    output
}

fn issued(output: &Output) {
    let pid = fs::read_to_string(OBS).unwrap();
    let expected = format!("[GNUPG:] PINENTRY_LAUNCHED {pid} ");
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .any(|line| line.starts_with(&expected))
    );
    fs::remove_file(OBS).unwrap();
}

pub(super) fn test() {
    assert!(
        fs::metadata(Path::new(HOME).join("S.gpg-agent"))
            .unwrap()
            .file_type()
            .is_socket()
    );
    fs::create_dir(SEED).unwrap();
    let key = command(
        SEED,
        &[
            "--pinentry-mode",
            "loopback",
            "--passphrase-fd",
            "0",
            "--quick-generate-key",
            UID,
            "default",
            "default",
            "0",
        ],
        format!("{}\n", samples::FIRST).as_bytes(),
    );
    assert!(key.status.success());
    let _ = Command::new(format!("{SW}/gpgconf"))
        .args(["--homedir", SEED, "--kill", "gpg-agent"])
        .status()
        .unwrap();
    let keys = Path::new(HOME).join("private-keys-v1.d");
    fs::create_dir_all(&keys).unwrap();
    for entry in fs::read_dir(Path::new(SEED).join("private-keys-v1.d")).unwrap() {
        let key = entry.unwrap();
        fs::copy(key.path(), keys.join(key.file_name())).unwrap();
    }
    fs::copy(
        Path::new(SEED).join("pubring.kbx"),
        Path::new(HOME).join("pubring.kbx"),
    )
    .unwrap();
    let sign = || command(HOME, &["--detach-sign", "--output", "-"], MESSAGE);
    let signed = sign();
    assert!(signed.status.success() && !signed.stdout.is_empty());
    issued(&signed);
    println!("AGENT_BOUND");
    let message = Path::new(SEED).join("message");
    fs::write(&message, MESSAGE).unwrap();
    assert!(
        command(
            HOME,
            &["--verify", "-", message.to_str().unwrap()],
            &signed.stdout
        )
        .status
        .success()
    );
    println!("AGENT_SIGNED");
    assert!(sign().status.success());
    assert!(!Path::new(OBS).exists());
    println!("AGENT_CACHED");
    let encrypted = command(
        HOME,
        &[
            "--trust-model",
            "always",
            "--recipient",
            "fixture@example.invalid",
            "--encrypt",
            "--output",
            "-",
        ],
        MESSAGE,
    );
    assert!(encrypted.status.success());
    assert!(
        Command::new(format!("{SW}/gpgconf"))
            .args(["--homedir", HOME, "--reload", "gpg-agent"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let plain = command(HOME, &["--decrypt", "--output", "-"], &encrypted.stdout);
    assert!(plain.status.success() && plain.stdout == MESSAGE);
    issued(&plain);
    println!("AGENT_DECRYPTED");
}
