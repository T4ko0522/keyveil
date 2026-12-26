//! Disposable-guest protocol. Only fixed fixture operations are permitted.
use super::*;

use std::io::{BufRead, BufReader};

pub(super) const CASES: [&str; 8] = [
    "local-denied",
    "pam-denied",
    "reauthenticated",
    "cached-denied",
    "cache-approved",
    "replay-denied",
    "disconnected",
    "after-start",
];
const DESTINATION: &str = "127.0.0.1";
const DIRECTORY: &str = "/home/keyveil-ssh";

struct Request {
    id: String,
    case: String,
    port: u16,
    user: &'static str,
}

impl Request {
    fn new(case: &str, id: &str) -> Option<Self> {
        let valid = id.len() == 36
            && id.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            });
        (CASES.contains(&case) && valid).then(|| Self {
            id: id.into(),
            case: case.into(),
            port: 2222,
            user: ACCOUNT,
        })
    }

    fn description(&self) -> String {
        // Both sides run the exact same Nix store binary; all operands are fixed or allowlisted.
        format!(
            "{}@{DESTINATION}:{} → root\nCreate one VM observation in {ROOT}\n{} payload {}\n{}\n{}",
            self.user,
            self.port,
            env::current_exe().unwrap().display(),
            self.case,
            DIRECTORY,
            self.id
        )
    }

    fn confirmation(&self) -> String {
        format!(
            "approve {}@{DESTINATION}:{} {} {}\n",
            self.user, self.port, self.id, self.case
        )
    }

    fn accepts(&self, reply: &str) -> bool {
        reply == self.confirmation()
    }
}

// One challenge belongs to one authenticated SSH channel. There is no second read,
// reconnection or retry. The password fixture stays entirely on the remote side.
pub(super) fn challenge(case: &str) {
    let account = match uid() {
        1101 => ACCOUNT,
        1102 => "keyveil-audit",
        _ => panic!("unexpected SSH account"),
    };
    assert_eq!(
        env::current_dir().unwrap(),
        Path::new("/home").join(account)
    );
    let connection = env::var("SSH_CONNECTION").unwrap();
    let mut fields = connection.split_ascii_whitespace().rev();
    let port = match fields.next() {
        Some("2222") => 2222,
        Some("2223") => 2223,
        _ => panic!("unexpected SSH port"),
    };
    assert_eq!(fields.next(), Some(DESTINATION));
    let id = fs::read_to_string("/proc/sys/kernel/random/uuid").unwrap();
    let mut request = Request::new(case, id.trim_end()).unwrap();
    request.user = account;
    request.port = port;
    println!("{}", request.id);
    std::io::stdout().flush().unwrap();
    let mut reply = String::new();
    std::io::stdin()
        .take(128)
        .read_to_string(&mut reply)
        .unwrap();
    if !request.accepts(&reply) {
        if case == "disconnected" {
            assert!(reply.is_empty());
            let receipts = Path::new(ROOT).join("receipts");
            fs::write(receipts.join("pending"), &request.id).unwrap();
            fs::rename(receipts.join("pending"), receipts.join("disconnected")).unwrap();
            return;
        }
        println!("refused");
        return;
    }
    // The second host and user are only negative controls and cannot run a payload.
    assert_eq!((account, port), (ACCOUNT, 2222));
    let result = match case {
        "pam-denied" => sudo(case, Some(b"wrong-fixture\n"), true),
        "reauthenticated" | "local-denied" | "after-start" => sudo(case, Some(PASSWORD), true),
        _ => sudo(case, None, false),
    };
    if result.status.success() {
        assert_eq!(result.stdout, b"uid=0\n");
        println!("executed");
    } else {
        assert_eq!(case, "pam-denied");
        println!("pam-denied");
    }
}

fn channel(case: &str, account: &str, port: &str) -> Child {
    assert!(CASES.contains(&case));
    Command::new(executable("ssh"))
        .args(["-F", "/dev/null", "-T", "-p", port, "-i"])
        .arg(format!("{ROOT}/identity"))
        .args([
            "-o",
            "IdentitiesOnly=yes",
            "-o",
            "IdentityAgent=none",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "GlobalKnownHostsFile=/dev/null",
            "-o",
            "ControlMaster=no",
            "-o",
            "ConnectTimeout=3",
            "-o",
        ])
        .arg(format!("UserKnownHostsFile={ROOT}/known_hosts"))
        .args(["-l", account, DESTINATION])
        .arg(format!(
            "{} challenge {case}",
            env::current_exe().unwrap().display()
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

fn button(allow: bool) -> Option<(usize, usize)> {
    // Locate the green check or red cross inside the isolated compositor.
    let image = success(
        Command::new(executable("grim"))
            .args(["-o", "HEADLESS-1", "-t", "ppm", "-"])
            .output()
            .unwrap(),
    );
    let pixels = image.splitn(4, |b| *b == b'\n').nth(3).unwrap();
    assert_eq!(pixels.len(), 1280 * 720 * 3);
    for (y, row) in pixels
        .as_chunks::<3>()
        .0
        .as_chunks::<1280>()
        .0
        .iter()
        .enumerate()
        .take(240)
        .skip(80)
    {
        for (offset, &[r, g, b]) in row[735..925].iter().enumerate() {
            if if allow {
                g > 150 && r < 105 && b < 155
            } else {
                r > 200 && g < 140 && b < 145
            } {
                return Some((offset + 735, y));
            }
        }
    }
    None
}

fn prompt(request: &Request, allow: bool) -> bool {
    let mut dialog = Command::new(executable("keyveil-ssh-askpass"))
        .env("SSH_ASKPASS_PROMPT", "confirm")
        .arg(request.description())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let (x, y) = loop {
        assert!(
            dialog.try_wait().unwrap().is_none(),
            "dialog closed before click"
        );
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "no confirmation button"
        );
        thread::sleep(Duration::from_millis(100));
        if let Some(first) = button(allow) {
            thread::sleep(Duration::from_millis(250));
            if button(allow) == Some(first) {
                break first;
            }
        }
    };
    for event in [
        format!("set {x} {y}"),
        "press button1".into(),
        "release button1".into(),
    ] {
        success(
            Command::new(executable("swaymsg"))
                .arg(format!("seat seat0 cursor {event}"))
                .output()
                .unwrap(),
        );
    }
    let response = bounded(dialog);
    assert!(response.stdout.is_empty());
    assert!(matches!(response.status.code(), Some(0 | 1)));
    response.status.success()
}

fn check_cross_target_replay(approved: &[u8]) {
    for (account, port, event) in [
        (ACCOUNT, "2223", "other-host-denied"),
        ("keyveil-audit", "2222", "other-user-denied"),
    ] {
        let mut client = channel("cache-approved", account, port);
        client.stdin.take().unwrap().write_all(approved).unwrap();
        let reply = String::from_utf8(success(bounded(client))).unwrap();
        let (challenge, outcome) = reply.split_once('\n').unwrap();
        assert!(Request::new("cache-approved", challenge).is_some());
        assert_eq!(outcome, "refused\n");
        println!("KEYVEIL_APPROVAL {event}");
    }
}

pub(super) fn observe() {
    assert_eq!(uid(), 1100);
    assert_eq!(env::var("HOME").unwrap(), "/home/fixture");
    assert_eq!(fs::read_dir("/sys/class/net").unwrap().count(), 1);
    assert!(Path::new("/sys/class/net/lo").exists());
    let mut previous = None;
    for case in CASES {
        let mut client = channel(case, ACCOUNT, "2222");
        let mut reader = BufReader::new(client.stdout.take().unwrap());
        let mut challenge = String::new();
        reader.read_line(&mut challenge).unwrap();
        let request = Request::new(case, challenge.trim_end()).unwrap();
        let accepted = match case {
            "replay-denied" => {
                client
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(previous.as_deref().unwrap())
                    .unwrap();
                false
            }
            "disconnected" => {
                client.kill().unwrap();
                assert!(!bounded(client).status.success());
                // Wait for EOF on the remote side before checking the root-owned marker.
                let receipt = Path::new(ROOT).join("receipts/disconnected");
                wait_file(&receipt);
                assert_eq!(fs::read_to_string(receipt).unwrap(), request.id);
                assert!(!Path::new(ROOT).join(case).exists());
                println!("KEYVEIL_APPROVAL {case}");
                continue;
            }
            _ => {
                let allow = !matches!(case, "local-denied" | "cached-denied");
                let accepted = prompt(&request, allow);
                assert_eq!(accepted, allow, "unexpected confirmation result");
                if accepted {
                    let reply = request.confirmation().into_bytes();
                    client.stdin.take().unwrap().write_all(&reply).unwrap();
                    previous = Some(reply);
                }
                accepted
            }
        };
        drop(client.stdin.take());
        if case == "after-start" {
            let started = Path::new(ROOT).join(case);
            wait_file(&started);
            assert!(!Path::new(ROOT).join("after-finished").exists());
            client.kill().unwrap();
            assert!(!bounded(client).status.success());
            let mut result = String::new();
            reader.read_to_string(&mut result).unwrap();
            assert!(result.is_empty());
            // A lost reply does not justify retrying the command.
            assert_eq!(fs::read(started).unwrap(), b"uid=0\n");
            println!("KEYVEIL_APPROVAL after-start-unknown");
            continue;
        }
        let output = bounded(client);
        assert!(output.status.success());
        let mut result = String::new();
        reader.read_to_string(&mut result).unwrap();
        let expected = if !accepted {
            "refused"
        } else if case == "pam-denied" {
            "pam-denied"
        } else {
            "executed"
        };
        assert_eq!(result.trim_end(), expected);
        let file = Path::new(ROOT).join(case);
        if expected == "executed" {
            assert_eq!(fs::read(file).unwrap(), b"uid=0\n");
            if case == "cache-approved" {
                check_cross_target_replay(previous.as_deref().unwrap());
            }
        } else {
            assert!(!file.exists());
        }
        println!("KEYVEIL_APPROVAL {case}");
    }
    println!("KEYVEIL_APPROVAL complete");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn even_identical_challenges_are_specific_to_host_and_login() {
        let mut request =
            Request::new("cache-approved", "12345678-1234-4321-baaa-123456789012").unwrap();
        let approved = request.confirmation();
        request.port = 2223;
        assert!(!request.accepts(&approved));
        let second = request.confirmation();
        request.user = "keyveil-audit";
        assert!(!request.accepts(&second));
    }

    #[test]
    fn approval_cannot_move_to_another_session_or_operation() {
        let first =
            Request::new("reauthenticated", "12345678-1234-4321-baaa-123456789012").unwrap();
        let approved = first.confirmation();
        assert!(first.accepts(&approved));
        let next = Request::new("reauthenticated", "12345678-1234-4321-baaa-123456789013").unwrap();
        assert!(!next.accepts(&approved));
        let changed =
            Request::new("cache-approved", "12345678-1234-4321-baaa-123456789012").unwrap();
        assert!(!changed.accepts(&approved));
        assert!(!first.accepts(""));
        assert!(!first.accepts(&format!("{approved}extra")));
        assert!(Request::new("cache-approved\nother", &first.id).is_none());
        assert!(Request::new("cache-approved", "bad\ninput").is_none());
    }
}
