#[path = "systemd_agent/request.rs"]
mod request;

use keyveil_credentials::display::RuneUi;
use std::{
    collections::HashSet,
    fs, io,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::PathBuf,
    process::ExitCode,
    thread,
    time::Duration,
};

fn directory() -> io::Result<PathBuf> {
    let root = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("missing runtime directory"))?;
    let metadata = fs::symlink_metadata(&root)?;
    if !root.is_absolute()
        || !metadata.is_dir()
        || metadata.uid() != unsafe { libc::geteuid() }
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
            || metadata.uid() != unsafe { libc::geteuid() }
            || metadata.mode() & 0o022 != 0
        {
            return Err(io::Error::other("invalid request directory"));
        }
    }
    Ok(directory)
}

fn run() -> io::Result<()> {
    if std::env::args().skip(1).collect::<Vec<_>>() != ["--user"] {
        return Err(io::Error::other("expected --user"));
    }
    let ui = RuneUi::load()?;
    let mut handled = HashSet::new();
    let directory = directory()?;
    loop {
        let paths = fs::read_dir(&directory)?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().as_encoded_bytes().starts_with(b"ask."))
            .map(|entry| entry.path())
            .collect::<HashSet<_>>();
        handled.retain(|path| paths.contains(path));
        for path in paths {
            if handled.contains(&path) {
                continue;
            }
            let Ok(request) = request::Request::load(&path) else {
                continue;
            };
            handled.insert(path);
            let answer = ui.agent_input("systemd", &request.message, || !request.valid());
            if let Some(answer) = answer {
                let _ = answer.expose_secret(|value| request.reply(Some(value)));
            } else {
                let _ = request.reply(None);
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => {
            eprintln!("systemd password agent unavailable");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
#[path = "systemd_agent/tests.rs"]
mod tests;
