#[path = "systemd_agent/relay.rs"]
mod relay;
#[path = "systemd_agent/request.rs"]
mod request;
#[path = "systemd_agent/watch.rs"]
mod watch;

use keyveil_credentials::display::{PasswordAnswer, RuneUi};
use std::{
    fs, io,
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    process::{Command, ExitCode},
};

const RETRY: u8 = 75;

fn request_directory() -> PathBuf {
    PathBuf::from(relay::DIRECTORY)
}

fn prompt(watcher: &std::ffi::OsStr) -> io::Result<ExitCode> {
    rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::TERM))?;
    // The watcher can exit between spawning this process and setting PDEATHSIG.
    let parent = rustix::process::getppid().ok_or_else(request::invalid)?;
    if watcher != std::ffi::OsStr::new(&parent.to_string()) {
        return Err(request::invalid());
    }
    let path = fs::read_link("/proc/self/fd/0")?;
    let directory = request_directory();
    if path.parent() != Some(directory.as_path())
        || !path
            .file_name()
            .is_some_and(|name| name.as_encoded_bytes().starts_with(b"ask."))
    {
        return Err(request::invalid());
    }
    let request = match relay::connect(&path) {
        Ok(request) => request,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound
                    | io::ErrorKind::ConnectionRefused
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::WouldBlock
                    | io::ErrorKind::TimedOut
                    | io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::Interrupted
            ) =>
        {
            return Ok(RETRY.into());
        }
        Err(_) => return Ok(ExitCode::SUCCESS),
    };
    if !request.matches(&fs::metadata("/proc/self/fd/0")?) {
        return Ok(ExitCode::SUCCESS);
    }
    let ui = RuneUi::load()?;
    let source = if keyveil_core::japanese() {
        "systemd（システム）"
    } else {
        "systemd (system)"
    };
    let answer = ui.password_input(source, &request.message, request.feedback, || {
        !request.valid()
    });
    match answer {
        Some(PasswordAnswer::Secret(value)) => {
            let sent = value
                .expose_secret(|value| request.reply(Some(value)))
                .is_ok();
            drop(value);
            if sent {
                ui.response_sent();
            }
        }
        // A session unable to show the dialog must not cancel other sessions' requests.
        None => {}
        Some(PasswordAnswer::Cancelled) => {
            let _ = request.reply(None);
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn run() -> io::Result<ExitCode> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [arg] if arg == "--reply" => return relay::run().map(|()| ExitCode::SUCCESS),
        [scope, arg, parent] if scope == "--system" && arg == "--prompt" => {
            return prompt(parent);
        }
        [arg] if arg == "--system" => (),
        [scope, ..] if scope == "--user" => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "user password requests have no authenticated issuer",
            ));
        }
        _ => return Err(io::Error::other("expected --system or --reply")),
    }
    let mut watcher = watch::Watcher::default();
    loop {
        for path in watcher.pending(&request_directory())? {
            // Rune's quit state lives for the process lifetime. Pin the selected file
            // on stdin and keep dialog state and all answers out of the watcher.
            let Ok(file) = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&path)
            else {
                continue;
            };
            let status = Command::new("/proc/self/exe")
                .args(&args)
                .arg("--prompt")
                .arg(std::process::id().to_string())
                .stdin(file)
                .status()?;
            if status.code() == Some(RETRY.into()) {
                watcher.retry(&path);
            }
        }
        watcher.wait()?;
    }
}

fn main() -> ExitCode {
    if keyveil_credentials::memory::protect().is_err() {
        return ExitCode::FAILURE;
    }
    match run() {
        Ok(status) => status,
        Err(_) => {
            eprintln!("systemd password agent unavailable");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
#[path = "systemd_agent/tests.rs"]
mod tests;
