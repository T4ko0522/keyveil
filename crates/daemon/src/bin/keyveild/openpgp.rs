//! Read only the fixed-width hints from yubikey-touch-detector. They do not
//! identify a request or prove a touch, even on a clean end of the wait.
use rustix::net::{self, AddressFamily, SocketAddrUnix, SocketFlags, SocketType};
use std::{
    io::{self, Read},
    os::unix::net::UnixStream,
    path::Path,
    time::{Duration, Instant},
};

const RETRY: Duration = Duration::from_secs(1);
const TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Default)]
pub(super) struct Detector {
    connection: Option<Connection>,
    retry_at: Option<Instant>,
}

impl Detector {
    pub fn waiting(&mut self, path: &Path, now: Instant, locked: bool) -> bool {
        if self.retry_at.is_some_and(|retry| now < retry) {
            return false;
        }
        if self.connection.is_none() {
            if locked {
                return false;
            }
            self.connection = Connection::connect(path).ok();
        }
        if let Some(connection) = &mut self.connection
            && let Ok(waiting) = connection.drain(now)
        {
            if locked {
                connection.suppress();
            }
            return !locked && waiting;
        }
        self.connection = None;
        self.retry_at = Some(now + RETRY);
        false
    }
}

enum Wait {
    Idle,
    Active(Instant),
    Suppressed,
}

struct Connection {
    socket: UnixStream,
    frame: [u8; 5],
    offset: usize,
    wait: Wait,
}

impl Connection {
    fn connect(path: &Path) -> io::Result<Self> {
        // Never block PAM notifications or a reload on a full listen queue.
        let fd = net::socket_with(
            AddressFamily::UNIX,
            SocketType::STREAM,
            SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
            None,
        )?;
        net::connect(&fd, &SocketAddrUnix::new(path)?)?;
        let socket = UnixStream::from(fd);
        if super::peer_uid(&socket)? != rustix::process::geteuid().as_raw() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self {
            socket,
            frame: [0; 5],
            offset: 0,
            wait: Wait::Idle,
        })
    }

    // Keep consuming end events while locked. A duplicate start, or a frame
    // split across unlock, must not restore a revoked notification.
    fn suppress(&mut self) {
        if matches!(self.wait, Wait::Active(_))
            || (self.offset > 0 && b"GPG_1".starts_with(&self.frame[..self.offset]))
        {
            self.wait = Wait::Suppressed;
        }
    }

    fn drain(&mut self, now: Instant) -> io::Result<bool> {
        // Bound work per pass even if a producer floods the socket.
        for _ in 0..64 {
            match self.socket.read(&mut self.frame[self.offset..]) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.offset += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    return Ok(
                        matches!(self.wait, Wait::Active(start) if now.duration_since(start) < TIMEOUT),
                    );
                }
                Err(e) => return Err(e),
            }
            if self.offset == self.frame.len() {
                self.offset = 0;
                match &self.frame {
                    b"GPG_1" if matches!(self.wait, Wait::Idle) => self.wait = Wait::Active(now),
                    b"GPG_0" => self.wait = Wait::Idle,
                    b"GPG_1" | b"U2F_1" | b"U2F_0" | b"MAC_1" | b"MAC_0" => (),
                    _ => return Err(io::ErrorKind::InvalidData.into()),
                }
            }
        }
        Err(io::ErrorKind::InvalidData.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, os::unix::net::UnixListener};

    #[test]
    fn locked_wait_stays_suppressed_until_the_next_operation() {
        let (mut sender, socket) = UnixStream::pair().unwrap();
        socket.set_nonblocking(true).unwrap();
        let mut connection = Connection {
            socket,
            frame: [0; 5],
            offset: 0,
            wait: Wait::Idle,
        };
        let now = Instant::now();
        sender.write_all(b"GPG_1").unwrap();
        assert!(connection.drain(now).unwrap());
        connection.suppress();
        sender.write_all(b"GPG_1").unwrap();
        assert!(!connection.drain(now).unwrap());
        sender.write_all(b"GPG_0GPG_1").unwrap();
        assert!(connection.drain(now).unwrap());
        sender.write_all(b"GPG_1").unwrap();
        assert!(!connection.drain(now + TIMEOUT).unwrap());
        sender.write_all(b"bogus").unwrap();
        assert!(connection.drain(now + TIMEOUT).is_err());
    }

    #[test]
    fn only_complete_gpg_frames_open_and_close_a_wait() {
        let path =
            std::env::temp_dir().join(format!("keyveil-detector-{}.sock", std::process::id()));
        let listener = UnixListener::bind(&path).unwrap();
        let _guard = super::super::SocketGuard(path.clone());
        listener.set_nonblocking(true).unwrap();
        let mut detector = Detector::default();
        let now = Instant::now();
        assert!(!detector.waiting(&path, now, false));
        let (mut sender, _) = listener.accept().expect("subscribe to the detector");
        sender.write_all(b"U2F_1MAC_1GPG").unwrap();
        assert!(!detector.waiting(&path, now, false));
        sender.write_all(b"_1U2F_0MAC_0").unwrap();
        assert!(detector.waiting(&path, now, false));
        sender.write_all(b"GPG_0").unwrap();
        assert!(!detector.waiting(&path, now, false));
        sender.write_all(b"GPG_").unwrap();
        assert!(!detector.waiting(&path, now, true));
        sender.write_all(b"1").unwrap();
        assert!(!detector.waiting(&path, now, false));
    }
}
