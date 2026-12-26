//! Private, single-request helper for the bundled age-plugin-yubikey.
use keyveil_credentials::display::RuneUi;
use keyveil_overlay::CredentialOperation;
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    process::getppid,
};
use std::{
    env, fs, io,
    os::{
        fd::AsFd,
        unix::{fs::FileTypeExt, net::UnixStream},
    },
    process::ExitCode,
};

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

fn run() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let action = args.next().ok_or(io::ErrorKind::InvalidInput)?;
    if args.next().is_some() || !(action == "pin" || action == "touch") {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let parent = getppid().ok_or(io::ErrorKind::NotConnected)?;
    let plugin = fs::read_link(format!("/proc/{parent}/exe"))?;
    let exe = env::current_exe()?;
    let prefix = exe
        .parent()
        .and_then(|dir| dir.parent())
        .ok_or(io::ErrorKind::NotFound)?;
    let response = fs::File::from(io::stdout().as_fd().try_clone_to_owned()?);
    if plugin != prefix.join("bin/age-plugin-yubikey")
        || !response.metadata()?.file_type().is_fifo()
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let cancelled = || getppid() != Some(parent) || disconnected(&io::stdin(), &response);
    let (stream, writer) = UnixStream::pair()?;
    stream.set_nonblocking(true)?;
    let caller_input = fs::File::from(io::stdin().as_fd().try_clone_to_owned()?);
    let caller_output = response.try_clone()?;
    let control = fs::File::from(io::stderr().as_fd().try_clone_to_owned()?);
    std::thread::spawn(move || {
        relay_control(control, caller_input, caller_output, writer, || {
            getppid() != Some(parent)
        })
    });
    let ui = RuneUi::load()?;
    if cancelled() {
        return Err(io::ErrorKind::NotConnected.into());
    }
    if action == "touch" {
        ui.signing_touch(CredentialOperation::Age, stream);
        Ok(())
    } else {
        let prompt = keyveil_plugin_pkcs11::piv::pin_prompt();
        // The relay closes this socket if either age or its plugin exits,
        // including while the PIN request is still queued for a display.
        let connection = stream.try_clone()?;
        let (pin, panel) = ui.operation_input(
            prompt,
            std::sync::Arc::new(stream),
            CredentialOperation::Age,
            connection,
        );
        let result = pin
            .ok_or_else(|| io::Error::from(io::ErrorKind::Interrupted))
            .and_then(|pin| send_pin(pin, &response, cancelled));
        if result.is_err() {
            panel.cancel();
        } else {
            panel.wait();
        }
        result
    }
}

fn send_pin(
    secret: rune_edit::SecretString,
    mut output: impl io::Write,
    cancelled: impl FnOnce() -> bool,
) -> io::Result<()> {
    secret.expose_secret(|pin| {
        if cancelled() || !(6..=8).contains(&pin.len()) || pin.chars().any(char::is_control) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        output.write_all(&[pin.len() as u8])?;
        output.write_all(pin.as_bytes())
    })?;
    drop(secret);
    output.flush()
}

fn relay_control(
    mut control: fs::File,
    caller_input: fs::File,
    caller_output: fs::File,
    mut writer: UnixStream,
    parent_ended: impl Fn() -> bool,
) {
    use std::io::{Read, Write};
    let mut byte = [0];
    loop {
        if parent_ended() || disconnected(&caller_input, &caller_output) {
            break;
        }
        let mut fds = [PollFd::new(&control, PollFlags::IN)];
        if poll(
            &mut fds,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 35_000_000,
            }),
        )
        .is_err()
        {
            break;
        }
        if !fds[0].revents().is_empty()
            && (control.read(&mut byte).ok() != Some(1)
                || !matches!(byte[0], b'T' | b'S')
                || writer.write_all(&byte).is_err())
        {
            break;
        }
        if byte == *b"S" {
            break;
        }
    }
}

// Only observe HUP/ERR. Reading stdin here would consume an age command.
fn disconnected(request: &impl AsFd, reply: &impl AsFd) -> bool {
    let mut pipes = [
        PollFd::new(request, PollFlags::empty()),
        PollFd::new(reply, PollFlags::empty()),
    ];
    !matches!(poll(&mut pipes, Some(&Timespec::default())), Ok(0))
}

#[cfg(test)]
#[path = "../../../crates/credentials/tests/support/pin_response.rs"]
mod pin_response;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn pin_is_wiped_on_disconnect_and_before_flush() {
        pin_response::verify(b"\x06QQQQQQ", |secret, output| {
            send_pin(secret, output, || false)
        });
    }

    #[test]
    fn a_withdrawn_pin_is_wiped_without_reaching_the_client() {
        pin_response::verify_withdrawal(|secret, output| send_pin(secret, output, || true));
    }

    #[test]
    fn completion_is_delivered_once_before_control_eof() {
        use std::os::fd::OwnedFd;
        let (request, _age) = io::pipe().unwrap();
        let (_reply_reader, reply) = io::pipe().unwrap();
        let (control, mut commands) = io::pipe().unwrap();
        let (mut panel, writer) = UnixStream::pair().unwrap();
        panel
            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        commands.write_all(b"TSST").unwrap();
        drop(commands);
        let thread = std::thread::spawn(move || {
            relay_control(
                fs::File::from(OwnedFd::from(control)),
                fs::File::from(OwnedFd::from(request)),
                fs::File::from(OwnedFd::from(reply)),
                writer,
                || false,
            )
        });
        let mut delivered = Vec::new();
        panel.read_to_end(&mut delivered).unwrap();
        assert_eq!(delivered, b"TS");
        thread.join().unwrap();
    }

    #[test]
    fn control_transfers_touch_and_ends_without_consuming_the_age_protocol() {
        use std::os::fd::OwnedFd;
        for cancel in [false, true] {
            let (request, mut age) = io::pipe().unwrap();
            let (_reply_reader, reply) = io::pipe().unwrap();
            let (control, mut commands) = io::pipe().unwrap();
            let (mut panel, writer) = UnixStream::pair().unwrap();
            panel
                .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                .unwrap();
            age.write_all(b"age protocol").unwrap();
            let mut unread = fs::File::from(OwnedFd::from(request));
            let inspect = unread.try_clone().unwrap();
            let thread = std::thread::spawn(move || {
                relay_control(
                    fs::File::from(OwnedFd::from(control)),
                    inspect,
                    fs::File::from(OwnedFd::from(reply)),
                    writer,
                    || false,
                )
            });
            commands.write_all(b"T").unwrap();
            let mut byte = [0];
            panel.read_exact(&mut byte).unwrap();
            assert_eq!(byte, *b"T");
            if cancel {
                drop(age);
            } else {
                drop(commands);
            }
            assert_eq!(panel.read(&mut byte).unwrap(), 0);
            thread.join().unwrap();
            let mut protocol = [0; 12];
            unread.read_exact(&mut protocol).unwrap();
            assert_eq!(&protocol, b"age protocol");
        }
    }

    #[test]
    fn either_disconnect_cancels_without_reading_the_age_protocol() {
        let (mut request, mut client) = io::pipe().unwrap();
        let (plugin, reply) = io::pipe().unwrap();
        client.write_all(b"unread").unwrap();
        assert!(!disconnected(&request, &reply));
        drop(client);
        assert!(disconnected(&request, &reply));
        let mut protocol = String::new();
        request.read_to_string(&mut protocol).unwrap();
        assert_eq!(protocol, "unread");

        let (request, _client) = io::pipe().unwrap();
        drop(plugin);
        assert!(disconnected(&request, &reply));
    }
}
