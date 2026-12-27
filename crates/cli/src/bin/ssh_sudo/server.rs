//! Runs once, as the SSH account. Only the host's sudo/PAM decides privilege.
use super::{
    request::{INVALID, Request},
    wire,
};
use keyveil_core::{Config, host::Program};
use std::{
    env, fs,
    io::{self, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Target {
    _executable: fs::File,
    directory: fs::File,
    file_id: (u64, u64, i64, i64, u64),
    directory_id: (u64, u64),
}

impl Target {
    fn capture(r: &Request) -> io::Result<Self> {
        let pin = |p: &Path| {
            fs::File::options()
                .read(true)
                .custom_flags(libc::O_PATH)
                .open(p)
        };
        let executable = pin(&r.inv.executable)?;
        let directory = pin(&r.inv.cwd)?;
        let file = executable.metadata()?;
        let dir = directory.metadata()?;
        if !file.is_file() || !dir.is_dir() {
            return Err(INVALID.into());
        }
        Ok(Self {
            _executable: executable,
            directory,
            file_id: (
                file.dev(),
                file.ino(),
                file.ctime(),
                file.ctime_nsec(),
                file.len(),
            ),
            directory_id: (dir.dev(), dir.ino()),
        })
    }
    fn verify(&self, r: &Request) -> io::Result<()> {
        keyveil_core::executable::pin(&r.inv.executable)?;
        let current = Self::capture(r)?;
        if self.file_id != current.file_id || self.directory_id != current.directory_id {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

fn verify_login(r: &Request) -> io::Result<()> {
    let connection = env::var("SSH_CONNECTION").map_err(|_| INVALID)?;
    let parts: Vec<_> = connection.split_ascii_whitespace().collect();
    if parts.len() != 4 || parts[3] != r.port.to_string() {
        return Err(INVALID.into());
    }
    let output = Command::new(option_env!("KEYVEIL_ID_PROGRAM").unwrap_or("/usr/bin/id"))
        .arg("-un")
        .stdin(Stdio::null())
        .output()?;
    if !output.status.success() || output.stdout != format!("{}\n", r.login).as_bytes() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

fn sudo(r: &Request, cache: bool) -> Command {
    let mut cmd = Program::Sudo.command();
    if !cache {
        cmd.arg("-k");
    }
    // Never use SSH stdin for authentication or share the control stream
    // with an elevated child. Only the remote system can supply AskPass.
    cmd.args(["-A", "-u", &r.user, "--"])
        .arg(&r.inv.executable)
        .args(&r.inv.arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

pub fn serve() -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(120);
    let input = io::stdin();
    let mut out = io::stdout().lock();
    let request = Request::decode(&wire::receive(&input, deadline)?)?;
    verify_login(&request)?;
    let cache = Config::load()?.agent_sudo.use_auth_cache;
    let mut command = sudo(&request, cache);
    let target = Target::capture(&request)?;
    let policy = if cache { "cache" } else { "fresh" };
    let id = format!("{} {policy}", keyveil_daemon::new_request_id()?);
    writeln!(out, "ready {id} {}", request.encode()?)?;
    out.flush()?;
    let reply = wire::receive(&input, deadline)?;
    if !request.accepts(&id, &reply) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    rustix::process::fchdir(&target.directory)?;
    target.verify(&request)?;
    // Pending input includes cancellation, a duplicate approval, or EOF.
    if wire::pending(&input, Duration::ZERO)? || Instant::now() >= deadline {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let mut child = command.spawn()?;
    loop {
        if let Some(status) = child.try_wait()? {
            let code = status.code().ok_or(io::ErrorKind::Interrupted)?;
            writeln!(out, "exit {id} {code}")?;
            return out.flush();
        }
        if Instant::now() >= deadline
            || wire::pending(&input, Duration::from_millis(30)).unwrap_or(true)
        {
            // sudo relays SIGTERM. A signal or a disconnected client is not
            // evidence that the command and all its descendants stopped.
            let pid = rustix::process::Pid::from_child(&child);
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
            for _ in 0..40 {
                if child.try_wait()?.is_some() {
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
            writeln!(out, "unknown {id}")?;
            return out.flush();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn sudo_receives_the_selected_account_and_unexpanded_arguments() {
        let r = Request::parse(
            &[
                "--host",
                "server",
                "--login",
                "alice",
                "--user",
                "backup",
                "--cwd",
                "/tmp",
                "--impact",
                "test",
                "--",
                "/bin/echo",
                "",
                "-u",
                "$HOME",
                "a\nb",
            ]
            .map(String::from),
        )
        .unwrap();
        for cache in [false, true] {
            let cmd = sudo(&r, cache);
            let mut expected = vec![
                "-A",
                "-u",
                "backup",
                "--",
                "/bin/echo",
                "",
                "-u",
                "$HOME",
                "a\nb",
            ];
            if !cache {
                expected.insert(0, "-k");
            }
            assert_eq!(cmd.get_program(), Program::Sudo.path());
            assert!(cmd.get_args().eq(expected));
        }
    }

    #[test]
    fn user_writable_target_is_rejected_even_without_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let first = tmp.path().join("one");
        let link = tmp.path().join("link");
        let work = tmp.path().join("work");
        fs::create_dir(&work).unwrap();
        fs::write(&first, "one").unwrap();
        fs::set_permissions(&first, fs::Permissions::from_mode(0o755)).unwrap();
        symlink(&first, &link).unwrap();
        let r = Request::parse(
            &[
                "--host",
                "server",
                "--login",
                "alice",
                "--cwd",
                work.to_str().unwrap(),
                "--impact",
                "example",
                "--",
                link.to_str().unwrap(),
            ]
            .map(String::from),
        )
        .unwrap();
        let pinned = Target::capture(&r).unwrap();
        assert_eq!(
            pinned.verify(&r).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn root_managed_executable_is_accepted_but_replaced_cwd_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("work");
        fs::create_dir(&work).unwrap();
        let r = Request::parse(
            &[
                "--host",
                "server",
                "--login",
                "alice",
                "--cwd",
                work.to_str().unwrap(),
                "--impact",
                "example",
                "--",
                "/bin/sh",
            ]
            .map(String::from),
        )
        .unwrap();
        let pinned = Target::capture(&r).unwrap();
        pinned.verify(&r).unwrap();
        fs::rename(&work, tmp.path().join("old")).unwrap();
        fs::create_dir(&work).unwrap();
        assert!(pinned.verify(&r).is_err());
    }
}
