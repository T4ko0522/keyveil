#[path = "systemd_agent/relay.rs"]
mod relay;
#[path = "systemd_agent/request.rs"]
mod request;
#[path = "systemd_agent/watch.rs"]
mod watch;

use keyveil_credentials::display::{PasswordAnswer, RuneUi};
use std::{
    fs, io,
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::PathBuf,
    process::{Command, ExitCode},
};

fn directory() -> io::Result<PathBuf> {
    let root = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("missing runtime directory"))?;
    let metadata = fs::symlink_metadata(&root)?;
    if !root.is_absolute()
        || !metadata.is_dir()
        || metadata.uid() != rustix::process::geteuid().as_raw()
        || metadata.mode() & 0o077 != 0
    {
        return Err(io::Error::other("invalid runtime directory"));
    }
    let systemd = root.join("systemd");
    let directory = systemd.join("ask-password");
    for path in [&systemd, &directory] {
        match fs::create_dir(path) {
            Ok(()) => fs::set_permissions(path, fs::Permissions::from_mode(0o700))?,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_dir()
            || metadata.uid() != rustix::process::geteuid().as_raw()
            || metadata.mode() & 0o022 != 0
        {
            return Err(io::Error::other("invalid request directory"));
        }
    }
    Ok(directory)
}

const RETRY: u8 = 75;

fn request_directory(system: bool) -> io::Result<PathBuf> {
    if system {
        Ok(PathBuf::from(relay::DIRECTORY))
    } else {
        directory()
    }
}

fn prompt(system: bool, watcher: &std::ffi::OsStr) -> io::Result<ExitCode> {
    rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::TERM))?;
    // The watcher can exit between spawning this process and setting PDEATHSIG.
    let parent = rustix::process::getppid().ok_or_else(request::invalid)?;
    if watcher != std::ffi::OsStr::new(&parent.to_string()) {
        return Err(request::invalid());
    }
    let path = fs::read_link("/proc/self/fd/0")?;
    let directory = request_directory(system)?;
    if path.parent() != Some(directory.as_path())
        || !path
            .file_name()
            .is_some_and(|name| name.as_encoded_bytes().starts_with(b"ask."))
    {
        return Err(request::invalid());
    }
    let load = if system {
        relay::connect
    } else {
        request::Request::load
    };
    let request = match load(&path) {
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
    let source = match (system, keyveil_core::japanese()) {
        (true, true) => "systemd（システム）",
        (true, false) => "systemd (system)",
        (false, true) => "systemd（ユーザー）",
        (false, false) => "systemd (user)",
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
        None if system => {}
        Some(PasswordAnswer::Cancelled) | None => {
            let _ = request.reply(None);
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn run() -> io::Result<ExitCode> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let system = match args.as_slice() {
        [arg] if arg == "--reply" => return relay::run().map(|()| ExitCode::SUCCESS),
        [scope, arg, parent] if scope == "--user" && arg == "--prompt" => {
            return prompt(false, parent);
        }
        [scope, arg, parent] if scope == "--system" && arg == "--prompt" => {
            return prompt(true, parent);
        }
        [arg] if arg == "--system" => true,
        [arg] if arg == "--user" => false,
        _ => return Err(io::Error::other("expected --user or --system")),
    };
    let mut watcher = watch::Watcher::default();
    loop {
        for path in watcher.pending(&request_directory(system)?)? {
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
