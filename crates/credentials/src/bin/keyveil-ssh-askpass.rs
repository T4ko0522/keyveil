mod caller;

use keyveil_credentials::{askpass, display::RuneUi, pinentry::Prompt, signing};
use keyveil_overlay::CredentialOperation;
use std::{
    env,
    fs::File,
    io::{self, Write},
    os::fd::{AsFd, AsRawFd},
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

static NOTIFICATION_ENDED: AtomicBool = AtomicBool::new(false);

extern "C" fn notification_ended(_: libc::c_int) {
    NOTIFICATION_ENDED.store(true, Ordering::Release);
}

fn main() -> ExitCode {
    if keyveil_credentials::memory::protect().is_err() {
        return ExitCode::FAILURE;
    }
    if run().is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

// OpenSSH may leave the original write descriptor open after duplicating it
// onto stdout. Keep exactly one writer so dropping it releases ssh immediately.
fn response_pipe() -> io::Result<File> {
    let response = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    let sink = File::options().write(true).open("/dev/null")?;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let pipe = response.metadata()?;
    for entry in std::fs::read_dir("/proc/self/fd")? {
        let entry = entry?;
        let Ok(fd) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        if fd == response.as_raw_fd() {
            continue;
        }
        let alias = fd >= 3
            && pipe.file_type().is_fifo()
            && std::fs::metadata(entry.path())
                .is_ok_and(|meta| meta.dev() == pipe.dev() && meta.ino() == pipe.ino());
        if fd != libc::STDOUT_FILENO && !alias {
            continue;
        }
        // SAFETY: before spawning any threads, these are stdout and its
        // inherited OpenSSH aliases. Neither owned file is a target.
        if unsafe { libc::dup2(sink.as_raw_fd(), fd) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(response)
}

fn run() -> Result<(), ()> {
    let mut args = env::args_os().skip(1);
    let prompt = args.next().ok_or(())?.into_string().map_err(|_| ())?;
    if args.next().is_some() {
        return Err(());
    }
    let mode = match env::var("SSH_ASKPASS_PROMPT") {
        Ok(value) if matches!(value.as_str(), "confirm" | "none") => Some(value),
        Err(env::VarError::NotPresent) => None,
        _ => return Err(()),
    };
    if mode.as_deref() == Some("none") {
        if askpass::touch_requested(&prompt)
            && let Ok(pid) = env::var("KEYVEIL_SSH_SIGN_PID")
            && let Ok(pid) = pid.parse()
            && let Some(mut stream) = signing::connect(pid)
            && stream.write_all(b"T").is_ok()
        {
            return Ok(());
        }
        // notify_start's stdout may be inherited from a terminal, not a response pipe.
        // OpenSSH terminates the notifier on completion and on failed attempts.
        let parent = rustix::process::getppid();
        // SAFETY: the handler only stores to a lock-free atomic. Install it
        // before starting any UI threads and leave it active until exit.
        let previous = unsafe {
            libc::signal(
                libc::SIGTERM,
                notification_ended as *const () as libc::sighandler_t,
            )
        };
        if previous == libc::SIG_ERR {
            return Err(());
        }
        let ui = RuneUi::load().map_err(|_| ())?;
        ui.ssh_notification(&prompt, || {
            NOTIFICATION_ENDED.load(Ordering::Acquire)
                || rustix::process::getppid() != parent
                || parent.is_none_or(|pid| pid.as_raw_nonzero().get() <= 1)
        });
        return Ok(());
    }
    let caller = if mode.is_none() {
        Some(caller::Caller::capture(caller::Source::Ssh).map_err(|_| ())?)
    } else {
        None
    };
    let mut ui = RuneUi::load().map_err(|_| ())?;
    let (pid_var, operation) = if env::var_os("KEYVEIL_SSH_SIGN_PID").is_some() {
        ("KEYVEIL_SSH_SIGN_PID", CredentialOperation::SshSign)
    } else {
        ("KEYVEIL_SSH_PID", CredentialOperation::Ssh)
    };
    if mode.is_none()
        && let Ok(pid) = env::var(pid_var)
        && let Ok(pid) = pid.parse()
        && let Some(mut stream) = signing::connect(pid)
    {
        stream.write_all(b"A").map_err(|_| ())?;
        stream.set_nonblocking(true).map_err(|_| ())?;
        // SAFETY: the launcher is still single-threaded, before starting Rune.
        unsafe {
            match libc::fork() {
                -1 => return Err(()),
                0 => {
                    libc::setsid();
                }
                _ => libc::_exit(0),
            }
        }
        let mut response = response_pipe().map_err(|_| ())?;
        caller
            .as_ref()
            .ok_or(())?
            .validate_response(&response)
            .map_err(|_| ())?;
        let (secret, panel) = ui.operation_input(
            Prompt {
                description: prompt,
                ..Default::default()
            },
            Arc::new(stream),
            operation,
            response.try_clone().map_err(|_| ())?,
        );
        let result = caller
            .as_ref()
            .ok_or(())?
            .validate_response(&response)
            .map_err(|_| ())
            .and_then(|_| secret.ok_or(()))
            .and_then(|secret| askpass::respond(secret, &mut response).map_err(|_| ()));
        // Release OpenSSH while the detached panel waits for completion.
        drop(response);
        panel.wait();
        return result;
    }
    if let Some(caller) = caller {
        let secret = ui.askpass_input(askpass::Source::Ssh, &prompt).ok_or(())?;
        caller.validate().map_err(|_| ())?;
        let mut response = keyveil_credentials::memory::response_file().map_err(|_| ())?;
        askpass::respond(secret, &mut response).map_err(|_| ())?;
        askpass::Ui::response_sent(&mut ui);
        return Ok(());
    }
    askpass::run(
        mode.as_deref(),
        &prompt,
        &mut ui,
        &mut keyveil_credentials::memory::response_file().map_err(|_| ())?,
    )
    .map_err(|_| ())
}

#[test]
fn ssh_gets_eof_while_the_panel_is_still_alive() {
    use std::{
        io::Read,
        process::{Command, Stdio},
    };
    const CHILD: &str = "KEYVEIL_TEST_PIPE_CHILD";
    if env::var_os(CHILD).is_some() {
        // Simulate the extra writer inherited from OpenSSH. Keep it open
        // until the parent has observed EOF and closed our stdin.
        let _alias = io::stdout().as_fd().try_clone_to_owned().unwrap();
        let mut writer = response_pipe().unwrap();
        writer.write_all(b"test-response\n").unwrap();
        drop(writer);
        let _ = io::stdin().read(&mut [0]);
        return;
    }
    let mut child = Command::new(env::current_exe().unwrap())
        .args(["--exact", "ssh_gets_eof_while_the_panel_is_still_alive"])
        .env(CHILD, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).unwrap();
        let _ = tx.send(bytes);
    });
    let output = rx.recv_timeout(std::time::Duration::from_secs(3));
    let waiting = child.try_wait().unwrap().is_none();
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    assert!(waiting && output.unwrap().ends_with(b"test-response\n"));
}
