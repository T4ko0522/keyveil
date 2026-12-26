//! One fresh process per request. Only the private inherited socket carries input.
use keyveil_credentials::display::{RuneUi, keyring};
use std::{
    io::{self, Read, Write},
    os::{fd::FromRawFd, unix::net::UnixStream},
    sync::Arc,
    time::Duration,
};
use zeroize::Zeroizing;
const MAX_FRAME: usize = 64 * 1024;
pub fn write_frame(mut socket: &UnixStream, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() > MAX_FRAME {
        return Err(io::ErrorKind::InvalidData.into());
    }
    socket.write_all(&(bytes.len() as u32).to_be_bytes())?;
    socket.write_all(bytes)
}
pub fn read_frame(mut socket: &UnixStream) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut header = [0; 4];
    socket.read_exact(&mut header)?;
    let size = u32::from_be_bytes(header) as usize;
    if size > MAX_FRAME {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut value = Zeroizing::new(vec![0; size]);
    socket.read_exact(&mut value)?;
    Ok(value)
}
pub fn disconnected(socket: &UnixStream) -> bool {
    use std::os::fd::AsRawFd;
    let mut fd = libc::pollfd {
        fd: socket.as_raw_fd(),
        events: 0,
        revents: 0,
    };
    // SAFETY: the descriptor remains owned by socket throughout poll.
    unsafe {
        libc::poll(&mut fd, 1, 0) < 0
            || fd.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
    }
}
pub fn run() -> io::Result<()> {
    // SAFETY: internal mode is exec'd with an owned UnixStream as stdin.
    let socket = Arc::new(unsafe { UnixStream::from_raw_fd(0) });
    socket.peer_addr()?;
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    socket.set_write_timeout(Some(Duration::from_secs(3)))?;
    let metadata = read_frame(&socket)?;
    let (mode, title, message, description, warning, continue_label, cancel_label): (
        u8,
        String,
        String,
        String,
        String,
        String,
        String,
    ) = serde_json::from_slice(&metadata)?;
    let kind = match mode {
        0 => keyring::Kind::Unlock,
        1 => keyring::Kind::Create,
        2 => keyring::Kind::Confirm,
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    let parent = socket.clone();
    let mut session = keyring::Session::start(
        RuneUi::load()?,
        keyring::Prompt {
            kind,
            title,
            message,
            description,
            warning,
            continue_label,
            cancel_label,
        },
        move || disconnected(&parent),
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(300);
    loop {
        if std::time::Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match session.poll() {
            Ok(Some(answer)) => {
                // Ready carries no secret. GCR's finish callback authorizes
                // the immediate, lease-checked transfer with a private byte.
                (&*socket).write_all(b"R")?;
                let mut command = [0];
                (&*socket).read_exact(&mut command)?;
                if command != *b"V" {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                if !answer.respond(|response| {
                    let bytes = match response {
                        keyring::Response::Password(value) => value.to_bytes_with_nul(),
                        keyring::Response::Confirmed => b"\x01",
                    };
                    write_frame(&socket, bytes).is_ok()
                        && (&*socket).read_exact(&mut command).is_ok()
                        && command == *b"A"
                }) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                return Ok(());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(error) => return Err(error.into()),
        }
    }
}
