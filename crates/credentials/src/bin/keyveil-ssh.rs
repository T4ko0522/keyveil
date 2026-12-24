//! OpenSSH's LocalCommand runs only after successful authentication.
use keyveil_credentials::signing::{self, Listener};
use std::{
    env,
    io::{self, Read, Write},
    os::unix::process::ExitStatusExt,
    process::{Command, ExitCode, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn send_completion(panel: Option<std::os::unix::net::UnixStream>) -> bool {
    panel.is_some_and(|mut stream| stream.write_all(b"S").is_ok())
}

fn main() -> io::Result<ExitCode> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() == 1 && args[0] == "--keyveil-connected" {
        if let Ok(ui) = keyveil_credentials::display::RuneUi::load() {
            ui.operation_completed(keyveil_overlay::CredentialOperation::Ssh);
        }
        return Ok(ExitCode::SUCCESS);
    }
    if args.len() == 2 && args[0] == "--connected" {
        let pid = args[1]
            .to_string_lossy()
            .parse()
            .map_err(|_| io::ErrorKind::InvalidInput)?;
        let mut stream = signing::connect(pid).ok_or(io::ErrorKind::ConnectionRefused)?;
        stream.write_all(b"S")?;
        let mut ack = [0];
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.read_exact(&mut ack)?;
        return Ok(ExitCode::SUCCESS);
    }
    let listener = Listener::bind()?;
    let pid = std::process::id();
    let helper = env::current_exe()?;
    // OpenSSH expands percent tokens before handing LocalCommand to the shell.
    let executable = helper.clone();
    let helper = quote(&helper.to_string_lossy().replace('%', "%%"));
    let mut ssh = Command::new(env::var_os("KEYVEIL_SSH_PROGRAM").unwrap_or_else(|| "ssh".into()));
    ssh.arg("-o")
        .arg("PermitLocalCommand=yes")
        .arg("-o")
        .arg(format!("LocalCommand={helper} --connected {pid}"))
        .args(args);
    ssh.env("KEYVEIL_SSH_PID", pid.to_string());
    ssh.env(
        "SSH_ASKPASS",
        env::current_exe()?.with_file_name("keyveil-ssh-askpass"),
    );
    ssh.env("SSH_ASKPASS_REQUIRE", "force");
    let done = Arc::new(AtomicBool::new(false));
    let stop = done.clone();
    let worker = thread::spawn(move || {
        let mut panel = None;
        while !stop.load(Ordering::Acquire) {
            if let Some(mut stream) = listener.try_accept() {
                let mut byte = [0];
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                if stream.read_exact(&mut byte).is_ok() {
                    match byte[0] {
                        b'A' => panel = Some(stream),
                        b'S' => {
                            if !send_completion(panel.take())
                                && let Ok(mut notification) = Command::new(&executable)
                                    .arg("--keyveil-connected")
                                    .stdin(Stdio::null())
                                    .stdout(Stdio::null())
                                    .stderr(Stdio::null())
                                    .spawn()
                            {
                                thread::spawn(move || notification.wait());
                            }
                            let _ = stream.write_all(b"A");
                            // Authentication is complete. Do not poll for the
                            // lifetime of an interactive SSH session.
                            break;
                        }
                        _ => {}
                    }
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
    });
    let result = ssh.status();
    done.store(true, Ordering::Release);
    let _ = worker.join();
    let exit = result?;
    Ok(ExitCode::from(
        exit.code()
            .unwrap_or_else(|| 128 + exit.signal().unwrap_or(1)) as u8,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completed_connection_needs_its_own_notice_after_progress_yields_to_touch() {
        let (wrapper, panel) = std::os::unix::net::UnixStream::pair().unwrap();
        drop(panel);
        assert!(!send_completion(Some(wrapper)));
    }
    #[test]
    fn local_command_quotes_shell_metacharacters() {
        assert_eq!(quote("/tmp/a b'c"), "'/tmp/a b'\\''c'");
    }
}
