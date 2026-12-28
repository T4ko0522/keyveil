//! Hand the original response descriptor to the protected renderer. The
//! desktop process never receives the password, even on a valid request.
use keyveil_credentials::{
    managed::{DENIED, Event, Role, wire},
    memory,
};
use keyveil_daemon::streams;
use std::{env, io, os::fd::AsFd, process::ExitCode};
fn run() -> io::Result<()> {
    memory::protect()?;
    if env::args_os().len() != 2 {
        return Err(DENIED.into());
    }
    let mut server = Role::Sudo.connect()?;
    streams::send_one(&server, io::stdout().as_fd())?;
    match wire::read(&mut server)? {
        Event::Exit(0) => Ok(()),
        _ => Err(DENIED.into()),
    }
}
fn main() -> ExitCode {
    if run().is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
