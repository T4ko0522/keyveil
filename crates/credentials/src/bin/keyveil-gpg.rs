//! Pass signature bytes directly to the caller. Only the GnuPG status pipe signals creation.
use keyveil_credentials::signing::{self, SigningDisplay};
use keyveil_daemon::{Client, Command as Request, Event};
use keyveil_overlay::CredentialOperation;
use std::{
    env,
    io::{self, BufRead, BufReader, Write},
    os::{
        fd::AsRawFd,
        unix::process::{CommandExt, ExitStatusExt},
    },
    process::{Command, ExitCode, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Debug, PartialEq, Eq)]
enum SigningEvent {
    Begin,
    Pinentry(u32),
}

fn forward_status(
    mut input: impl BufRead,
    mut output: impl Write,
    mut observe: impl FnMut(SigningEvent),
) -> io::Result<bool> {
    let mut created = false;
    let mut signing = false;
    let mut line = Vec::new();
    while input.read_until(b'\n', &mut line)? != 0 {
        if !signing && line.starts_with(b"[GNUPG:] BEGIN_SIGNING ") {
            signing = true;
            observe(SigningEvent::Begin);
        }
        if signing
            && let Some(rest) = line.strip_prefix(b"[GNUPG:] PINENTRY_LAUNCHED ")
            && let Some(pid) = rest.split(u8::is_ascii_whitespace).next()
            && let Ok(pid) = std::str::from_utf8(pid).unwrap_or_default().parse::<u32>()
        {
            observe(SigningEvent::Pinentry(pid));
        }
        created |= line.starts_with(b"[GNUPG:] SIG_CREATED ");
        output.write_all(&line)?;
        line.clear();
    }
    Ok(created)
}

fn on_signed(created: io::Result<bool>, success: bool, notify: impl FnOnce()) -> io::Result<()> {
    if success && created? {
        notify();
    }
    Ok(())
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

fn needs_card_refresh<'a>(args: impl IntoIterator<Item = &'a std::ffi::OsStr>) -> bool {
    args.into_iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "-bsau")
}

fn main() -> io::Result<ExitCode> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if signing::run_display(&args, CredentialOperation::Gpg) {
        return Ok(ExitCode::SUCCESS);
    }

    let mut gpg = Command::new(env::var_os("KEYVEIL_GPG_PROGRAM").unwrap_or_else(|| "gpg".into()));
    // Git requests status on stderr for signing. Leave verification and its stdout alone.
    if !args.first().is_some_and(|arg| arg == "--status-fd=2") {
        return Err(gpg.args(args).exec());
    }
    let args = &args[1..];
    if needs_card_refresh(args.iter().map(|arg| arg.as_os_str())) {
        // Discover newly inserted cards without consuming Git's input or requiring a card.
        let _ = Command::new(gpg.get_program())
            .arg("--card-status")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let (reader, writer) = io::pipe()?;
    let fd = writer.as_raw_fd();
    gpg.arg(format!("--status-fd={fd}")).args(args);
    // SAFETY: fcntl is async-signal-safe. Clear CLOEXEC only in the child, while writer is live.
    unsafe {
        gpg.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = gpg.spawn()?;
    drop(writer);
    let display = Arc::new(Mutex::new(Some(SigningDisplay::default())));
    let created = forward_status(
        BufReader::new(reader),
        io::stderr().lock(),
        |event| match event {
            SigningEvent::Begin => watch_touch(display.clone()),
            SigningEvent::Pinentry(pid) => {
                let mut next = SigningDisplay::default();
                if let Some(stream) = signing::connect(pid) {
                    next.attach(stream);
                }
                if let Ok(mut panel) = display.lock() {
                    *panel = Some(next);
                }
            }
        },
    );
    let exit = child.wait()?;
    let mut panel = display
        .lock()
        .map_err(|_| io::Error::other("signing display unavailable"))?
        .take()
        .ok_or_else(|| io::Error::other("signing display unavailable"))?;
    on_signed(created, exit.success(), || panel.complete())?;
    Ok(ExitCode::from(
        exit.code()
            .unwrap_or_else(|| 128 + exit.signal().unwrap_or(1)) as u8,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_successful_signature_creation_triggers_the_overlay() {
        let signed = b"[GNUPG:] BEGIN_SIGNING H10\n[GNUPG:] SIG_CREATED D 22 10 00 1 ABCD\n";
        for (status, success, expected) in [
            (&signed[..], true, true),
            (&signed[..], false, false),
            (&b"[GNUPG:] GOODSIG dummy\n"[..], true, false),
            (&b"[GNUPG:] PINENTRY_LAUNCHED 1\n"[..], true, false),
            (&b"[GNUPG:] FAILURE sign 1\n"[..], false, false),
        ] {
            let mut forwarded = vec![];
            let created = forward_status(status, &mut forwarded, |_| {});
            assert_eq!(forwarded, status);
            let mut shown = false;
            on_signed(created, success, || shown = true).unwrap();
            assert_eq!(shown, expected);
        }
    }
}

#[test]
fn only_follow_pinentries_for_this_signing_operation() {
    let status = b"[GNUPG:] PINENTRY_LAUNCHED 1\n[GNUPG:] BEGIN_SIGNING H10\n[GNUPG:] PINENTRY_LAUNCHED 42 foo\n[GNUPG:] PINENTRY_LAUNCHED 43\n";
    let mut ids = vec![];
    assert!(!forward_status(&status[..], io::sink(), |event| ids.push(event)).unwrap());
    assert_eq!(
        ids,
        [
            SigningEvent::Begin,
            SigningEvent::Pinentry(42),
            SigningEvent::Pinentry(43)
        ]
    );
}

#[test]
fn card_refresh_is_limited_to_git_signing() {
    use std::ffi::OsStr;
    assert!(needs_card_refresh(
        ["--status-fd=2", "-bsau", "key"].map(OsStr::new)
    ));
    assert!(needs_card_refresh(["-bsau", "key"].map(OsStr::new)));
    assert!(!needs_card_refresh(
        ["--verify", "signature"].map(OsStr::new)
    ));
    assert!(!needs_card_refresh(["--", "-bsau"].map(OsStr::new)));
}
