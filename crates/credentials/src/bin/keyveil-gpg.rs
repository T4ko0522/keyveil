//! Pass signature bytes directly to the caller. Only the GnuPG status pipe signals creation.
use keyveil_credentials::display::RuneUi;
use std::{
    env,
    io::{self, BufRead, BufReader, Write},
    os::{
        fd::AsRawFd,
        unix::process::{CommandExt, ExitStatusExt},
    },
    process::{Command, ExitCode, Stdio},
};

const SHOW: &str = "--keyveil-signature-created";

fn forward_status(
    mut input: impl BufRead,
    mut output: impl Write,
    mut launched: impl FnMut(u32),
) -> io::Result<bool> {
    let mut created = false;
    let mut signing = false;
    let mut line = Vec::new();
    while input.read_until(b'\n', &mut line)? != 0 {
        signing |= line.starts_with(b"[GNUPG:] BEGIN_SIGNING ");
        if signing
            && let Some(rest) = line.strip_prefix(b"[GNUPG:] PINENTRY_LAUNCHED ")
            && let Some(pid) = rest.split(u8::is_ascii_whitespace).next()
            && let Ok(pid) = std::str::from_utf8(pid).unwrap_or_default().parse::<u32>()
        {
            launched(pid);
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

fn notify() {
    // The animation must not delay Git or keep its pipes open.
    if let Ok(exe) = env::current_exe() {
        let _ = Command::new(exe)
            .arg(SHOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

fn needs_card_refresh<'a>(args: impl IntoIterator<Item = &'a std::ffi::OsStr>) -> bool {
    args.into_iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "-bsau")
}

fn main() -> io::Result<ExitCode> {
    let mut args = env::args_os().skip(1).peekable();
    if args.len() == 1 && args.peek().is_some_and(|arg| arg == SHOW) {
        if let Ok(ui) = RuneUi::load() {
            ui.signature_created();
        }
        return Ok(ExitCode::SUCCESS);
    }

    let mut gpg = Command::new(env::var_os("KEYVEIL_GPG_PROGRAM").unwrap_or_else(|| "gpg".into()));
    // Git requests status on stderr for signing. Leave verification and its stdout alone.
    let git_status = args.next_if(|arg| arg == "--status-fd=2").is_some();
    let args: Vec<_> = args.collect();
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
    let mut panel = None;
    let launched = |pid| panel = keyveil_credentials::signing::connect(pid);
    let created = if git_status {
        forward_status(BufReader::new(reader), io::stderr().lock(), launched)
    } else {
        forward_status(BufReader::new(reader), io::sink(), launched)
    };
    let exit = child.wait()?;
    on_signed(created, exit.success(), || {
        if panel.is_none_or(|mut stream| stream.write_all(b"S").is_err()) {
            notify();
        }
    })?;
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
    assert!(!forward_status(&status[..], io::sink(), |id| ids.push(id)).unwrap());
    assert_eq!(ids, [42, 43]);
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
