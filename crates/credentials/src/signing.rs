//! A signature's private channel carries touch hints and completion, never secrets.
use keyveil_overlay::CredentialOperation;
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    net::sockopt::socket_peercred,
    process::getuid,
};
use std::{
    ffi::OsString,
    io::{self, Write},
    os::{
        fd::{AsFd, OwnedFd},
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixListener, UnixStream},
    },
    process::{Command, Stdio},
};

const WAIT: &str = "--keyveil-signature-wait";
const DONE: &str = "--keyveil-signature-created";

/// One instance per signing process. A PIN retry replaces the previous channel.
#[derive(Default)]
pub struct SigningDisplay {
    panel: Option<UnixStream>,
}

impl SigningDisplay {
    pub fn attach(&mut self, stream: UnixStream) {
        self.panel = Some(stream);
    }

    fn send(&mut self, byte: u8) -> bool {
        self.panel
            .as_mut()
            .is_some_and(|panel| panel.write_all(&[byte]).is_ok())
    }

    pub fn touch(&mut self) {
        if self.send(b'T') {
            return;
        }
        if let Ok((sender, receiver)) = UnixStream::pair()
            && spawn_display(WAIT, OwnedFd::from(receiver).into()).is_ok()
        {
            self.attach(sender);
        }
    }

    pub fn complete(&mut self) {
        if !self.send(b'S') {
            let _ = spawn_display(DONE, Stdio::null());
        }
    }
}

fn spawn_display(mode: &str, input: Stdio) -> io::Result<()> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg(mode)
        .stdin(input)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

pub fn run_display(args: &[OsString], operation: CredentialOperation) -> bool {
    let [arg] = args else { return false };
    if arg != WAIT && arg != DONE {
        return false;
    }
    if let Ok(ui) = crate::display::RuneUi::load() {
        if arg == DONE {
            ui.operation_completed(operation);
        } else if let Ok(fd) = io::stdin().as_fd().try_clone_to_owned() {
            let stream = UnixStream::from(fd);
            if stream.peer_addr().is_ok() && stream.set_nonblocking(true).is_ok() {
                ui.signing_touch(operation, stream);
            }
        }
    }
    true
}

fn address(pid: u32) -> io::Result<SocketAddr> {
    SocketAddr::from_abstract_name(format!("keyveil-sign-{}-{pid}", getuid().as_raw()))
}

pub fn connect(pid: u32) -> Option<UnixStream> {
    let socket = UnixStream::connect_addr(&address(pid).ok()?).ok()?;
    let peer = socket_peercred(&socket).ok()?;
    (peer.uid == getuid() && peer.pid.as_raw_nonzero().get() as u32 == pid).then_some(socket)
}

pub struct Listener(UnixListener);
impl Listener {
    pub fn bind() -> io::Result<Self> {
        let listener = UnixListener::bind_addr(&address(std::process::id())?)?;
        listener.set_nonblocking(true)?;
        Ok(Self(listener))
    }
    pub fn accept(self) -> Option<UnixStream> {
        // GPG reports the PID just before GETPIN. Allow for wrapper scheduling.
        let timeout = Timespec {
            tv_sec: 0,
            tv_nsec: 60_000_000,
        };
        poll(&mut [PollFd::new(&self.0, PollFlags::IN)], Some(&timeout)).ok()?;
        self.try_accept()
    }
    pub fn try_accept(&self) -> Option<UnixStream> {
        let (socket, _) = self.0.accept().ok()?;
        socket.set_nonblocking(true).ok()?;
        (socket_peercred(&socket).ok()?.uid == getuid()).then_some(socket)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Waiting,
    Touch,
    Completed,
    Stopped,
}

pub(crate) fn status(mut stream: &UnixStream) -> Status {
    use std::io::Read;
    let mut byte = [0];
    match stream.read(&mut byte) {
        Ok(1) if byte == *b"T" => Status::Touch,
        Ok(1) if byte == *b"S" => Status::Completed,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            Status::Waiting
        }
        _ => Status::Stopped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn disconnect_and_invalid_messages_never_report_success() {
        for (message, expected) in [
            (b"".as_slice(), Status::Stopped),
            (b"X", Status::Stopped),
            (b"S", Status::Completed),
        ] {
            let (mut sender, receiver) = UnixStream::pair().unwrap();
            receiver.set_nonblocking(true).unwrap();
            assert_eq!(status(&receiver), Status::Waiting);
            sender.write_all(message).unwrap();
            drop(sender);
            assert_eq!(status(&receiver), expected);
        }
    }
}

#[test]
fn touch_and_result_share_the_signing_channel() {
    for success in [false, true] {
        let (writer, reader) = UnixStream::pair().unwrap();
        reader.set_nonblocking(true).unwrap();
        let mut display = SigningDisplay::default();
        display.attach(writer);
        display.touch();
        assert_eq!(status(&reader), Status::Touch);
        assert_eq!(status(&reader), Status::Waiting);
        if success {
            display.complete();
        }
        drop(display);
        assert_eq!(
            status(&reader),
            if success {
                Status::Completed
            } else {
                Status::Stopped
            }
        );
    }
}
