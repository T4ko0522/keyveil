//! Exercise actual systemd user requests inside the disposable guest.
use super::{
    Action, Process, SW, check_clean, check_protected, children, enter, wait_for, wait_idle,
    wait_interaction,
};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(super) fn run() {
    wait_idle();
    let mut agent = Process(
        Command::new(format!("{SW}/keyveil-systemd-agent"))
            .arg("--user")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut output = agent.0.stdout.take().unwrap();
    let standard = thread::spawn(move || {
        let mut bytes = Vec::new();
        output.read_to_end(&mut bytes).unwrap();
        bytes
    });
    let mut errors = agent.0.stderr.take().unwrap();
    let diagnostics = thread::spawn(move || {
        let mut bytes = Vec::new();
        errors.read_to_end(&mut bytes).unwrap();
        bytes
    });
    let directory =
        PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap()).join("systemd/ask-password");
    wait_for("systemd user request directory", || {
        assert!(
            agent.0.try_wait().unwrap().is_none(),
            "systemd agent exited"
        );
        directory.is_dir()
    });

    for (action, text) in Action::sequence() {
        assert!(
            agent.0.try_wait().unwrap().is_none(),
            "systemd agent exited"
        );
        // A timeout also yields a failed query with empty output. Require
        // withdrawal and reaping well before the request can expire.
        let started = Instant::now();
        let mut query = Process(
            Command::new(format!("{SW}/systemd-ask-password"))
                .args([
                    "--user",
                    "--no-tty",
                    "--echo=masked",
                    "--timeout=90",
                    "Keyveil guest fixture",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut request = None;
        wait_for("systemd user request", || {
            assert!(
                query.0.try_wait().unwrap().is_none(),
                "request exited early"
            );
            request = request_paths(&directory, query.0.id());
            request.is_some()
        });
        let (file, socket) = request.unwrap();
        wait_interaction(&mut agent);
        let prompts = children(agent.0.id());
        assert_eq!(prompts.len(), 1, "expected one systemd prompt");
        check_protected(prompts[0]);
        enter(action, text);
        if matches!(action, Action::Disconnect) {
            query.0.kill().unwrap();
        }
        let result = query.wait("systemd user result");
        let mut output = Vec::new();
        query
            .0
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut output)
            .unwrap();
        let mut errors = Vec::new();
        query
            .0
            .stderr
            .take()
            .unwrap()
            .read_to_end(&mut errors)
            .unwrap();
        check_clean(&errors);
        if matches!(action, Action::Submit) {
            assert!(result.success(), "systemd answer was rejected");
            assert!(
                output == format!("{text}\n").as_bytes(),
                "unexpected systemd answer"
            );
        } else {
            assert!(!result.success(), "withdrawn systemd request succeeded");
            assert!(
                output.is_empty(),
                "withdrawn systemd request returned an answer"
            );
        }
        wait_idle();
        wait_for("systemd prompt reaped", || {
            children(agent.0.id()).is_empty()
        });
        assert!(
            started.elapsed() < Duration::from_secs(45),
            "late systemd response"
        );
        if matches!(action, Action::Disconnect) {
            // SIGKILL cannot run the request origin's unlink handlers. Remove
            // only the artifacts previously tied to this exact request PID.
            remove_if_present(&file);
            remove_if_present(&socket);
        }
        assert!(
            !file.exists() && !socket.exists(),
            "systemd request artifacts remained"
        );
        assert!(
            agent.0.try_wait().unwrap().is_none(),
            "systemd watcher exited"
        );
        println!(
            "KEYVEIL_VM systemd secret_lifecycle=true response_checked=true prompt_reaped=true"
        );
    }
    agent.0.kill().unwrap();
    agent.0.wait().unwrap();
    check_clean(&diagnostics.join().unwrap());
    check_clean(&standard.join().unwrap());
}

fn request_paths(directory: &Path, pid: u32) -> Option<(PathBuf, PathBuf)> {
    fs::read_dir(directory)
        .unwrap()
        .flatten()
        .find_map(|entry| {
            if !entry.file_name().as_encoded_bytes().starts_with(b"ask.") {
                return None;
            }
            let contents = fs::read_to_string(entry.path()).ok()?;
            if !contents.lines().any(|line| line == format!("PID={pid}")) {
                return None;
            }
            let socket = contents
                .lines()
                .find_map(|line| line.strip_prefix("Socket="))?;
            let socket = PathBuf::from(socket);
            assert_eq!(
                socket.parent(),
                Some(directory),
                "unexpected systemd reply directory"
            );
            Some((entry.path(), socket))
        })
}

fn remove_if_present(path: &Path) {
    if let Err(error) = fs::remove_file(path) {
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::NotFound,
            "request cleanup failed"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_cleanup_is_bound_to_the_exact_origin_pid() {
        let directory = tempfile::tempdir().unwrap();
        for (name, pid) in [("ask.other", 11000), ("ask.current", 1100)] {
            fs::write(
                directory.path().join(name),
                format!(
                    "[Ask]\nPID={pid}\nSocket={}/s-{pid}\n",
                    directory.path().display()
                ),
            )
            .unwrap();
        }
        let (request, socket) = request_paths(directory.path(), 1100).unwrap();
        assert_eq!(request, directory.path().join("ask.current"));
        assert_eq!(socket, directory.path().join("s-1100"));
        assert!(request_paths(directory.path(), 110).is_none());
        remove_if_present(&request);
        remove_if_present(&request);
        assert!(directory.path().join("ask.other").is_file());
    }
}
