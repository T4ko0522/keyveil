//! Native Polkit conversations inside the disposable microVM.
use super::{
    Action, Process, SW, check_clean, check_protected, children, enter, samples, wait_for,
    wait_idle, wait_interaction,
};
use std::{
    env, fs,
    io::Read,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

fn cases() -> impl Iterator<Item = (Action, &'static str, bool)> {
    // Only FIRST is valid for the guest. A fresh correct reply alone would
    // not distinguish a new input from a password carried over by the agent.
    [
        Action::Submit,
        Action::Cancel,
        Action::Lock,
        Action::Disconnect,
    ]
    .into_iter()
    .flat_map(|action| {
        [
            (action, samples::FIRST, action == Action::Submit),
            (Action::Submit, samples::NEXT, false),
            (Action::Submit, samples::FIRST, true),
        ]
    })
}

pub(super) fn run() {
    wait_idle();
    let mut agent = Process(
        Command::new(format!("{SW}/keyveil-polkit-agent"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut stdout = agent.0.stdout.take().unwrap();
    let output = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).unwrap();
        bytes
    });
    let mut stderr = agent.0.stderr.take().unwrap();
    let diagnostic = thread::spawn(move || {
        let mut bytes = Vec::new();
        stderr.read_to_end(&mut bytes).unwrap();
        bytes
    });
    let mut broker = None;
    wait_for("Polkit broker startup", || {
        assert!(
            agent.0.try_wait().unwrap().is_none(),
            "Polkit agent exited at startup"
        );
        let children = children(agent.0.id());
        assert!(children.len() <= 1, "unexpected Polkit broker count");
        broker = children.first().copied();
        broker.is_some()
    });
    let broker = broker.unwrap();
    check_protected(broker);
    // Object publication precedes authority registration. The subsequent
    // pkexec requests must reach the UI with their built-in agent disabled.
    thread::sleep(Duration::from_millis(800));
    let program = env::var_os("KEYVEIL_VM_ID_PROGRAM").unwrap();
    for (index, (action, text, authorized)) in cases().enumerate() {
        assert!(
            agent.0.try_wait().unwrap().is_none(),
            "Polkit agent exited between requests"
        );
        let mut request = Process(
            Command::new("/run/wrappers/bin/pkexec")
                .arg("--disable-internal-agent")
                .arg(&program)
                .arg("-u")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        println!("KEYVEIL_VM polkit_secret case={index} action={action:?} requested=true");
        let mut conversation = None;
        wait_for("Polkit conversation startup", || {
            assert!(
                request.0.try_wait().unwrap().is_none(),
                "Polkit request exited before its conversation"
            );
            let current = children(broker);
            assert!(
                current.len() <= 1,
                "unexpected concurrent Polkit conversation"
            );
            conversation = current.first().copied();
            conversation.is_some()
        });
        wait_interaction(&mut agent);
        check_protected(conversation.unwrap());
        enter(action, text);
        if matches!(action, Action::Disconnect) {
            request.0.kill().unwrap();
        }
        let status = request.wait("Polkit secret result");
        let mut answer = Vec::new();
        request
            .0
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut answer)
            .unwrap();
        let mut errors = Vec::new();
        request
            .0
            .stderr
            .take()
            .unwrap()
            .read_to_end(&mut errors)
            .unwrap();
        check_clean(&answer);
        check_clean(&errors);
        assert!(
            reply_matches(
                status.code(),
                &answer,
                authorized,
                matches!(action, Action::Disconnect)
            ),
            "unexpected Polkit secret result for case {index}, code {:?}, bytes {}",
            status.code(),
            answer.len()
        );
        wait_idle();
        wait_for("Polkit conversation reaped", || children(broker).is_empty());
        assert!(
            agent.0.try_wait().unwrap().is_none(),
            "Polkit agent did not survive withdrawal"
        );
        println!(
            "KEYVEIL_VM polkit_secret case={index} authorized={authorized} conversation_reaped=true"
        );
    }
    agent.0.kill().unwrap();
    agent.0.wait().unwrap();
    wait_for("Polkit broker stopped", || stopped(broker));
    check_clean(&output.join().unwrap());
    check_clean(&diagnostic.join().unwrap());
}

fn reply_matches(code: Option<i32>, answer: &[u8], authorized: bool, disconnected: bool) -> bool {
    if authorized {
        code == Some(0) && answer == b"0\n"
    } else if disconnected {
        code.is_none() && answer.is_empty()
    } else {
        matches!(code, Some(126 | 127)) && answer.is_empty()
    }
}

fn stopped(pid: u32) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/status")) {
        Ok(status) => status.lines().any(|line| {
            line.starts_with("State:") && (line.contains("Z (zombie)") || line.contains("X (dead)"))
        }),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_password_cannot_mask_a_wrong_answer_after_withdrawal() {
        let steps = cases().collect::<Vec<_>>();
        for action in [Action::Cancel, Action::Lock, Action::Disconnect] {
            let index = steps.iter().position(|step| step.0 == action).unwrap();
            let (_, previous, accepted) = steps[index];
            assert!(!accepted);
            let (next, answer, accepted) = steps[index + 1];
            assert!(next == Action::Submit && answer != previous && !accepted);
            assert!(matches!(steps[index + 2], (Action::Submit, _, true)));
        }
    }

    #[test]
    fn only_a_confirmed_root_result_authorizes() {
        assert!(reply_matches(Some(0), b"0\n", true, false));
        assert!(!reply_matches(Some(0), b"1100\n", true, false));
        assert!(!reply_matches(None, b"", true, false));
        assert!(!reply_matches(Some(0), b"0\n", false, false));
        assert!(!reply_matches(Some(127), b"0\n", false, false));
        assert!(reply_matches(Some(127), b"", false, false));
        assert!(reply_matches(None, b"", false, true));
        assert!(!reply_matches(Some(0), b"", false, true));
    }
}
