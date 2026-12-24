//! Private, single-request helper for the bundled age-plugin-yubikey.
use keyveil_plugin_pkcs11::piv;
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    process::getppid,
};
use std::{
    env, fs, io,
    os::{fd::AsFd, unix::fs::FileTypeExt},
    process::ExitCode,
};

fn main() -> ExitCode {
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
    if action == "touch" {
        piv::touch("age", cancelled)
    } else {
        piv::pin("age", None).run(&response, cancelled)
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
mod tests {
    use super::*;
    use std::io::{Read, Write};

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
