//! Real Authority and PAM conversations in the parent-verified disposable guest.
use super::{Process, SW, status, wait_for};
use std::{
    env,
    io::Read,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

pub(super) fn run() {
    assert_eq!(status()["state"], "idle");
    let mut agent = Process(
        Command::new(format!("{SW}/keyveil-polkit-agent"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    // Allow registration to complete. Every pkexec must independently obtain
    // an Interaction lease without using its built-in text agent.
    thread::sleep(Duration::from_millis(800));
    let program = env::var_os("KEYVEIL_VM_ID_PROGRAM").expect("guest ID program");
    for (index, reply) in [
        Reply::Correct,
        Reply::Incorrect,
        Reply::Cancel,
        Reply::Correct,
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            agent.0.try_wait().unwrap().is_none(),
            "Polkit agent exited between conversations"
        );
        let mut request = Process(
            Command::new("/run/wrappers/bin/pkexec")
                .arg("--disable-internal-agent")
                .arg(&program)
                .arg("-u")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        println!("KEYVEIL_VM polkit conversation={index} request_started=true");
        wait_for("polkit display lease", || {
            assert!(
                request.0.try_wait().unwrap().is_none(),
                "pkexec exited before displaying the challenge"
            );
            let state = status();
            state["state"] == "active" && state["kind"] == "Interaction"
        });
        // The lease precedes the entry animation. Keep the keyboard attached
        // through focus, text entry and the final key release.
        thread::sleep(Duration::from_millis(1200));
        let (text, key) = reply.keys();
        let mut typing = Process(
            Command::new(format!("{SW}/wtype"))
                .args([
                    "-s", "1500", "-d", "60", text, "-s", "200", "-k", key, "-s", "150",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let mut focus = Process(
            Command::new(format!("{SW}/keyveil"))
                .arg("focus")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );
        assert!(
            focus.wait("polkit focus").success(),
            "Polkit challenge did not accept focus"
        );
        println!("KEYVEIL_VM polkit conversation={index} focus_requested=true");
        assert!(
            typing.wait("polkit typing").success(),
            "virtual keyboard input failed"
        );
        let code = request.wait("polkit authentication").code();
        let mut stdout = Vec::new();
        request
            .0
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut stdout)
            .unwrap();
        assert!(
            reply.accepts(code, &stdout),
            "unexpected Polkit authentication result {code:?}, output length {}",
            stdout.len()
        );
        wait_for("polkit lease returned", || status()["state"] == "idle");
        assert!(
            agent.0.try_wait().unwrap().is_none(),
            "Polkit parent exited after authentication"
        );
        println!(
            "KEYVEIL_VM polkit conversation={index} reply={reply:?} exit={} lease_returned=true",
            code.unwrap()
        );
    }
    agent.0.kill().unwrap();
    agent.0.wait().unwrap();
    println!("KEYVEIL_VM polkit repeated_pam=true same_agent=true");
}

#[derive(Clone, Copy, Debug)]
enum Reply {
    Correct,
    Incorrect,
    Cancel,
}

impl Reply {
    fn keys(self) -> (&'static str, &'static str) {
        match self {
            Self::Correct => ("aaaaa", "Return"),
            Self::Incorrect => ("bbbbb", "Return"),
            Self::Cancel => ("aaaaa", "Escape"),
        }
    }

    fn accepts(self, code: Option<i32>, stdout: &[u8]) -> bool {
        match self {
            Self::Correct => code == Some(0) && stdout == b"0\n",
            Self::Incorrect => code == Some(127) && stdout.is_empty(),
            Self::Cancel => matches!(code, Some(126 | 127)) && stdout.is_empty(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_never_authorizes_the_entered_password() {
        assert_eq!(Reply::Cancel.keys(), ("aaaaa", "Escape"));
        assert!(!Reply::Cancel.accepts(Some(0), b"0\n"));
        assert!(!Reply::Cancel.accepts(None, b""));
        assert!(!Reply::Cancel.accepts(Some(127), b"0\n"));
    }

    #[test]
    fn root_result_and_authentication_rejection_are_distinct() {
        assert!(Reply::Correct.accepts(Some(0), b"0\n"));
        assert!(Reply::Incorrect.accepts(Some(127), b""));
        assert!(!Reply::Correct.accepts(Some(0), b"1100\n"));
        assert!(!Reply::Incorrect.accepts(Some(127), b"0\n"));
        assert!(!Reply::Incorrect.accepts(Some(1), b""));
        assert!(!Reply::Incorrect.accepts(None, b""));
    }
}
