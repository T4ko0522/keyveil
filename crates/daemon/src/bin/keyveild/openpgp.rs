//! Read only the fixed-width hints from yubikey-touch-detector. They do not
//! identify a request or prove a touch, even on a clean end of the wait.
use keyveil_daemon::touch_hints::Hints;
use rustix::net::{self, AddressFamily, SocketAddrUnix, SocketFlags, SocketType};
use std::{
    io::{self, Read},
    os::unix::net::UnixStream,
    path::Path,
    time::{Duration, Instant},
};

const RETRY: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct Detector {
    connection: Option<Connection>,
    retry_at: Option<Instant>,
    hints: Hints,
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
        if let Some(connection) = &mut self.connection {
            if connection.drain(&mut self.hints, now).is_ok() {
                if locked {
                    self.hints.suppress(&connection.frame[..connection.offset]);
                }
                // U2F includes WebAuthn, and HMAC has no hardware validation.
                // Neither may reach the notification child or signing relay.
                return self.hints.openpgp_waiting(now);
            }
            self.hints.disconnect();
        }
        self.connection = None;
        self.retry_at = Some(now + RETRY);
        false
    }
}

struct Connection {
    socket: UnixStream,
    frame: [u8; 5],
    offset: usize,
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
        })
    }

    fn drain(&mut self, hints: &mut Hints, now: Instant) -> io::Result<()> {
        // Bound work per pass even if a producer floods the socket.
        for _ in 0..64 {
            match self.socket.read(&mut self.frame[self.offset..]) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.offset += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e),
            }
            if self.offset == self.frame.len() {
                self.offset = 0;
                hints.observe(&self.frame, now)?;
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
        let mut detector = Detector {
            connection: Some(Connection {
                socket,
                frame: [0; 5],
                offset: 0,
            }),
            ..Default::default()
        };
        let path = Path::new("unused");
        let now = Instant::now();
        sender.write_all(b"GPG_1").unwrap();
        assert!(detector.waiting(path, now, false));
        assert!(!detector.waiting(path, now, true));
        sender.write_all(b"GPG_1").unwrap();
        assert!(!detector.waiting(path, now, false));
        sender.write_all(b"GPG_0GPG_1").unwrap();
        assert!(detector.waiting(path, now, false));
        sender.write_all(b"GPG_1").unwrap();
        let expired = now + Duration::from_secs(120);
        assert!(!detector.waiting(path, expired, false));
        sender.write_all(b"bogus").unwrap();
        assert!(!detector.waiting(path, expired, false));
        assert!(detector.connection.is_none());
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
