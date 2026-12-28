//! Pass signature bytes directly to the caller. Only the GnuPG status pipe signals creation.
use keyveil_credentials::{
    managed::{self, gpg::Operation},
    signing::{self, SigningDisplay},
};
use keyveil_daemon::{Client, Command as Request, Event};
use keyveil_overlay::CredentialOperation;
use std::{
    env,
    fs::File,
    io::{self, Write},
    os::{fd::AsFd, unix::process::CommandExt},
    process::{Command, ExitCode},
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Default)]
struct Progress {
    started: bool,
    created: bool,
}

impl Progress {
    fn observe(&mut self, line: &str, begin: impl FnOnce()) {
        if !self.started && line.starts_with("[GNUPG:] BEGIN_SIGNING ") {
            self.started = true;
            begin();
        }
        self.created |= self.started && line.starts_with("[GNUPG:] SIG_CREATED ");
    }

    fn complete(&self, code: u8) -> bool {
        code == 0 && self.created
    }
}

// The detector can suggest a wait, but only this GPG process can signal success.
fn watch_touch(display: Arc<Mutex<Option<SigningDisplay>>>) {
    std::thread::spawn(move || {
        let Ok(mut client) = keyveil_daemon::socket_path().and_then(|path| Client::connect(&path))
        else {
            return;
        };
        let mut waiting = false;
        loop {
            match client.send(&Request::WatchOpenPgp) {
                Ok(Event::OpenPgpWaiting) if !waiting => {
                    let Ok(mut current) = display.lock() else {
                        return;
                    };
                    let Some(panel) = current.as_mut() else {
                        return;
                    };
                    panel.touch();
                    waiting = true;
                }
                Ok(Event::OpenPgpWaiting) => {}
                Ok(Event::Idle) => waiting = false,
                _ => return,
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
}

fn parse(args: &[String]) -> io::Result<(Operation, Option<String>)> {
    let mut action = None;
    let mut key = None;
    let mut armor = false;
    let mut path = None;
    let mut iter = args.iter();
    let invalid = io::ErrorKind::InvalidInput;
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-bsau" if action.is_none() && key.is_none() => {
                action = Some(true);
                armor = true;
                key = Some(iter.next().ok_or(invalid)?.clone());
            }
            "-b" | "--detach-sign" if action.is_none() => action = Some(true),
            "--sign" | "-s" if action.is_none() => action = Some(false),
            "--decrypt" | "-d" if action.is_none() && !armor && key.is_none() => {
                let file = match iter.as_slice() {
                    [] => None,
                    [file] if !file.starts_with('-') || file == "-" => Some(file.clone()),
                    _ => return Err(invalid.into()),
                };
                return Ok((Operation::Decrypt, file));
            }
            "-a" | "--armor" if !armor => armor = true,
            "-u" | "--local-user" if key.is_none() => {
                key = Some(iter.next().ok_or(invalid)?.clone())
            }
            "--" if iter.len() == 1 => {
                path = iter.next().cloned();
            }
            name if (!name.starts_with('-') || name == "-") && iter.len() == 0 => {
                path = Some(name.to_string())
            }
            _ => return Err(invalid.into()),
        }
    }
    let request = Operation::Sign {
        key,
        armor,
        detached: action.ok_or(invalid)?,
    };
    request.validate()?;
    Ok((request, path))
}

fn public_query(args: &[String]) -> bool {
    let mut iter = args.iter().map(String::as_str).peekable();
    while matches!(
        iter.peek(),
        Some(&"--status-fd=1" | &"--status-fd=2" | &"--keyid-format=long")
    ) {
        iter.next();
    }
    match iter.next() {
        Some("--list" | "--list-keys" | "--version") => iter.next().is_none(),
        Some("--verify") => iter.all(|s| s == "-" || !s.starts_with('-')),
        _ => false,
    }
}

fn run() -> io::Result<ExitCode> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if signing::run_display(&args, CredentialOperation::Gpg) {
        return Ok(ExitCode::SUCCESS);
    }
    let args = args
        .into_iter()
        .map(|s| s.into_string().map_err(|_| io::ErrorKind::InvalidInput))
        .collect::<Result<Vec<_>, _>>()?;
    if public_query(&args) {
        let program = env::var_os("KEYVEIL_GPG_PROGRAM").unwrap_or_else(|| "gpg".into());
        return Err(Command::new(program).args(args).exec());
    }
    let status = args.first().is_some_and(|s| s == "--status-fd=2");
    let (request, path) = parse(&args[usize::from(status)..])?;
    let input = match path.as_deref() {
        None | Some("-") => io::stdin().as_fd().try_clone_to_owned()?,
        Some(path) => File::open(path)?.into(),
    };
    let display = Arc::new(Mutex::new(Some(SigningDisplay::default())));
    let mut progress = Progress::default();
    let code = managed::Operation::Gpg(request).run(&input, &io::stdout(), |line| {
        let managed::Progress::Gpg(line) = line else {
            return Err(managed::DENIED.into());
        };
        progress.observe(&line, || watch_touch(display.clone()));
        if status {
            io::stderr().write_all(line.as_bytes())?;
        }
        Ok(())
    })?;
    let panel = display
        .lock()
        .map_err(|_| io::Error::other("signing display"))?
        .take();
    if let Some(mut panel) = panel
        && progress.complete(code)
    {
        panel.complete();
    }
    Ok(ExitCode::from(code))
}

fn main() -> ExitCode {
    run().unwrap_or_else(|_| {
        eprintln!("Keyveil: managed GPG operation unavailable");
        ExitCode::FAILURE
    })
}

#[test]
fn hints_and_other_statuses_never_substitute_for_signature_creation() {
    let mut starts = 0;
    let mut progress = Progress::default();
    for line in [
        "[GNUPG:] SIG_CREATED D 22",
        "[GNUPG:] PINENTRY_LAUNCHED 42",
        "[GNUPG:] BEGIN_SIGNING H10",
        "[GNUPG:] BEGIN_SIGNING H10",
        "[GNUPG:] GOODSIG dummy",
        "[GNUPG:] FAILURE sign 1",
    ] {
        progress.observe(line, || starts += 1);
        assert!(!progress.complete(0));
    }
    assert_eq!(starts, 1);
    progress.observe("[GNUPG:] SIG_CREATED D 22 10 00 1 ABCD", || panic!());
    assert!(!progress.complete(1));
    assert!(progress.complete(0));
}

#[test]
fn signing_and_decryption_require_typed_requests() {
    let args = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
    assert_eq!(
        parse(&args("-bsau 0149ABEF")).unwrap().0,
        Operation::Sign {
            key: Some("0149ABEF".into()),
            armor: true,
            detached: true
        }
    );
    assert_eq!(
        parse(&args("--decrypt cipher")).unwrap(),
        (Operation::Decrypt, Some("cipher".into()))
    );
    for command in [
        "--options /tmp/file --sign",
        "--pinentry-mode loopback --sign",
        "--verify --sign",
        "--decrypt --show-session-key",
        "-bsau --output",
    ] {
        assert!(!public_query(&args(command)));
        assert!(parse(&args(command)).is_err());
    }
}
