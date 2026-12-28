//! Pass sudo's original response pipe to the already visible, protected UI.
//! Neither the terminal service nor this helper ever reads the password.
use keyveil_credentials::{
    managed::{DENIED, LIMIT, sudo},
    memory,
};
use keyveil_daemon::streams;
use rustix::{
    net::sockopt::socket_peercred,
    process::{getppid, getuid},
};
use std::{
    env,
    io::{self, Read},
    os::{fd::AsFd, unix::net::UnixStream},
    process::ExitCode,
    thread,
    time::{Duration, Instant},
};

fn run() -> io::Result<()> {
    memory::protect()?;
    if env::args_os().len() != 2 {
        return Err(DENIED.into());
    }
    let uid = getuid().as_raw();
    let owner = sudo::broker_uid()?;
    let parent = getppid().ok_or(DENIED)?;
    let address = sudo::address(uid, parent.as_raw_nonzero().get() as u32)?;
    // sudo may exec AskPass before the display learns the new child PID.
    let start = Instant::now();
    let mut display = loop {
        match UnixStream::connect_addr(&address) {
            Ok(socket) => break socket,
            Err(e)
                if e.kind() == io::ErrorKind::ConnectionRefused
                    && start.elapsed() < Duration::from_secs(2) =>
            {
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(e),
        }
    };
    if owner == uid || socket_peercred(&display)?.uid.as_raw() != owner || getppid() != Some(parent)
    {
        return Err(DENIED.into());
    }
    display.set_write_timeout(Some(Duration::from_secs(1)))?;
    display.set_read_timeout(Some(LIMIT))?;
    streams::send_one(&display, io::stdout().as_fd())?;
    let mut sent = [0];
    display.read_exact(&mut sent)?;
    if sent != *b"Y" {
        return Err(DENIED.into());
    }
    Ok(())
}

fn main() -> ExitCode {
    if run().is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
