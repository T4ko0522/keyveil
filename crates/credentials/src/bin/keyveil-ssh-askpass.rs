//! The broker accepts only a direct child of its own OpenSSH process.
mod caller;
use keyveil_credentials::{
    askpass,
    managed::{
        DENIED, Role,
        dialog::{self, Answer, Dialog},
    },
    memory,
};
use std::{
    env,
    fs::File,
    io::{self, Read},
    os::fd::{AsFd, AsRawFd},
    process::ExitCode,
};

fn main() -> ExitCode {
    if memory::protect().and_then(|()| run()).is_ok() {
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

fn notify(kind: u8) -> io::Result<()> {
    let mut channel = dialog::channel(Role::Ssh, kind)?;
    let mut accepted = [0];
    channel.read_exact(&mut accepted)?;
    if accepted != *b"Y" {
        return Err(DENIED.into());
    }
    Ok(())
}
fn run() -> io::Result<()> {
    Role::Ssh.require_owner()?;
    let mut args = env::args_os().skip(1);
    let prompt = args
        .next()
        .and_then(|s| s.into_string().ok())
        .ok_or(DENIED)?;
    if args.next().is_some() {
        return Err(DENIED.into());
    }
    if prompt == "--keyveil-connected" && env::var_os("SSH_ASKPASS_PROMPT").is_none() {
        return notify(b'C');
    }
    let request = match env::var("SSH_ASKPASS_PROMPT") {
        Ok(mode) if mode == "none" => {
            if askpass::touch_requested(&prompt) {
                return notify(b'T');
            }
            let _ = dialog::request_on(dialog::channel(Role::Ssh, b'P')?, Dialog::Notice(prompt));
            return Ok(());
        }
        Ok(mode) if mode == "confirm" => Dialog::Confirmation(prompt),
        Err(env::VarError::NotPresent) => Dialog::Password(prompt),
        _ => return Err(DENIED.into()),
    };
    let confirmation = matches!(request, Dialog::Confirmation(_));
    let caller = caller::Caller::capture(caller::Source::Ssh)?;
    let mut response = response_pipe()?;
    let (answer, receipt) = dialog::request_on(dialog::channel(Role::Ssh, b'P')?, request)?;
    caller.validate_response(&response)?;
    match answer {
        Answer::Accepted if confirmation => (),
        Answer::Input(secret) if !confirmation => {
            askpass::respond(secret, &mut response).map_err(|_| DENIED)?
        }
        _ => return Err(DENIED.into()),
    }
    drop(response);
    receipt.sent();
    Ok(())
}

#[test]
fn ssh_gets_eof_while_the_panel_is_still_alive() {
    use std::{
        io::{Read, Write},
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
