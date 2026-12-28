//! Private adapter rendezvous for one command tree. The socket name only
//! routes a request. Check its origin again before releasing a response.
use super::authority::Process;
use keyveil_credentials::managed::{DENIED, Role};
use rustix::net::sockopt::socket_peercred;
use std::{
    fs,
    io::{self, Read},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    process,
    time::Duration,
};

pub(super) struct Listener {
    socket: UnixListener,
    path: PathBuf,
    role: Role,
}
impl Listener {
    pub(super) fn bind(role: Role) -> io::Result<Self> {
        let path = role.private_channel(process::id());
        if let Err(e) = fs::remove_file(&path)
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(e);
        }
        let listener = UnixListener::bind(&path)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            socket: listener,
            path,
            role,
        })
    }

    pub(super) fn issued(&self, issuer: &Process, sock: &UnixStream) -> io::Result<bool> {
        match self.role {
            Role::Ssh => issuer.issued(sock),
            Role::Git => issuer.descendant(sock),
            _ => Err(DENIED.into()),
        }
    }

    pub(super) fn next(&self, issuer: &Process) -> io::Result<Option<(UnixStream, Process, u8)>> {
        let (mut sock, _) = match self.socket.accept() {
            Ok(pair) => pair,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(e) => return Err(e),
        };
        if !self.issued(issuer, &sock)? {
            return Err(DENIED.into());
        }
        let peer = Process::new(socket_peercred(&sock)?.pid.as_raw_nonzero().get() as u32)?;
        let timeout = Some(Duration::from_secs(1));
        sock.set_read_timeout(timeout)?;
        sock.set_write_timeout(timeout)?;
        let mut command = [0];
        sock.read_exact(&mut command)?;
        if !peer.matches(&sock) || !self.issued(issuer, &sock)? {
            return Err(DENIED.into());
        }
        Ok(Some((sock, peer, command[0])))
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
