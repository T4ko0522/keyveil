//! The status channel carries only a completion byte, never Assuan data.
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    net::sockopt::socket_peercred,
    process::getuid,
};
use std::{
    io,
    os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixListener, UnixStream},
    },
};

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
    Signed,
    Stopped,
}

pub(crate) fn status(mut stream: &UnixStream) -> Status {
    use std::io::Read;
    let mut byte = [0];
    match stream.read(&mut byte) {
        Ok(1) if byte == *b"S" => Status::Signed,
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
            (b"S", Status::Signed),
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
