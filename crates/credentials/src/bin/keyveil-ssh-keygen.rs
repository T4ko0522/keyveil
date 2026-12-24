//! Git's gpg.ssh.program. AskPass termination alone cannot attest to signing.
use keyveil_credentials::signing::{self, Listener, SigningDisplay};
use keyveil_overlay::CredentialOperation;
use std::{
    env,
    ffi::OsString,
    io::{self, Read},
    os::unix::{
        net::UnixStream,
        process::{CommandExt, ExitStatusExt},
    },
    process::{Command, ExitCode},
    time::Duration,
};

fn is_signing(args: &[OsString]) -> bool {
    matches!(args, [mode, action, ..] if mode == "-Y" && action == "sign")
}

fn main() -> io::Result<ExitCode> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if signing::run_display(&args, CredentialOperation::SshSign) {
        return Ok(ExitCode::SUCCESS);
    }
    let mut keygen = Command::new("ssh-keygen");
    keygen.args(&args);
    if !is_signing(&args) {
        return Err(keygen.exec());
    }
    let executable = env::current_exe()?;
    let listener = Listener::bind()?;
    let mut child = keygen
        .env("KEYVEIL_SSH_SIGN_PID", std::process::id().to_string())
        .env(
            "SSH_ASKPASS",
            executable.with_file_name("keyveil-ssh-askpass"),
        )
        .env("SSH_ASKPASS_REQUIRE", "force")
        .spawn()?;
    let mut display = SigningDisplay::default();
    let mut pending = Vec::new();
    let exit = loop {
        receive(&listener, &mut pending, &mut display);
        if let Some(exit) = child.try_wait()? {
            // A notifier may have connected immediately before ssh-keygen exited.
            receive(&listener, &mut pending, &mut display);
            break exit;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    if exit.success() {
        display.complete();
    }
    Ok(ExitCode::from(
        exit.code()
            .unwrap_or_else(|| 128 + exit.signal().unwrap_or(1)) as u8,
    ))
}

fn receive(listener: &Listener, pending: &mut Vec<UnixStream>, display: &mut SigningDisplay) {
    while pending.len() < 64 {
        let Some(stream) = listener.try_accept() else {
            break;
        };
        pending.push(stream);
    }
    let mut index = 0;
    while index < pending.len() {
        let mut byte = [0];
        match pending[index].read(&mut byte) {
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                index += 1
            }
            result => {
                let stream = pending.remove(index);
                if result.is_ok_and(|read| read == 1) {
                    match byte[0] {
                        b'A' => display.attach(stream),
                        b'T' => display.touch(),
                        _ => (),
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sign_operations_enable_completion_tracking() {
        for (args, expected) in [
            (&["-Y", "sign", "-n", "git"][..], true),
            (&["-Y", "verify"][..], false),
            (&["-Y", "find-principals"][..], false),
            (&["-Y", "check-novalidate"][..], false),
            (&["-l", "-f", "-Y", "sign"][..], false),
        ] {
            let args: Vec<_> = args.iter().map(std::ffi::OsString::from).collect();
            assert_eq!(is_signing(&args), expected);
        }
    }

    #[test]
    fn touch_and_input_events_are_consumed_during_signing() {
        use keyveil_credentials::signing::connect;
        use std::io::Write;
        let listener = Listener::bind().unwrap();
        let mut first = connect(std::process::id()).unwrap();
        let mut last = connect(std::process::id()).unwrap();
        let mut pending = Vec::new();
        let mut display = SigningDisplay::default();
        receive(&listener, &mut pending, &mut display);
        assert_eq!(pending.len(), 2);
        first.write_all(b"A").unwrap();
        last.write_all(b"T").unwrap();
        receive(&listener, &mut pending, &mut display);
        assert!(pending.is_empty());
        first
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut byte = [0];
        first.read_exact(&mut byte).unwrap();
        assert_eq!(byte, *b"T");
        let mut invalid = connect(std::process::id()).unwrap();
        invalid.write_all(b"S").unwrap();
        let closed = connect(std::process::id()).unwrap();
        drop(closed);
        receive(&listener, &mut pending, &mut display);
        assert!(pending.is_empty());
        display.complete();
        first.read_exact(&mut byte).unwrap();
        assert_eq!(byte, *b"S");
    }
}
