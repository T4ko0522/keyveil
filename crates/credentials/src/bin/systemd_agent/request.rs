use std::os::fd::AsRawFd;
use std::{
    fs::{self, OpenOptions},
    io::{self, Read},
    os::unix::{
        fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
        net::UnixDatagram,
    },
    path::{Path, PathBuf},
};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid password request")
}
fn identity(m: &fs::Metadata) -> (u64, u64) {
    (m.dev(), m.ino())
}
fn owned(m: &fs::Metadata) -> bool {
    m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o022 == 0
}
fn read(path: &Path) -> io::Result<(fs::Metadata, String)> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !owned(&metadata) || !metadata.is_file() || metadata.len() > 65536 {
        return Err(invalid());
    }
    let mut text = String::new();
    file.take(65537).read_to_string(&mut text)?;
    if text.len() > 65536 {
        return Err(invalid());
    }
    Ok((metadata, text))
}
fn now() -> io::Result<u64> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(time.tv_sec as u64 * 1_000_000 + time.tv_nsec as u64 / 1000)
}

pub struct Request {
    path: PathBuf,
    text: String,
    id: (u64, u64),
    socket_path: PathBuf,
    socket_id: (u64, u64),
    socket: UnixDatagram,
    pid: i32,
    deadline: u64,
    pub message: String,
}
impl Request {
    pub fn load(path: &Path) -> io::Result<Self> {
        let parent = path.parent().ok_or_else(invalid)?;
        let directory = fs::symlink_metadata(parent)?;
        if !directory.is_dir() || !owned(&directory) {
            return Err(invalid());
        }
        let (metadata, text) = read(path)?;
        let mut section = false;
        let mut fields = std::collections::HashMap::new();
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                section = line == "[Ask]";
                continue;
            }
            if section
                && let Some((key, value)) = line.split_once('=')
                && fields.insert(key, value).is_some()
            {
                return Err(invalid());
            }
        }
        if fields
            .get("Silent")
            .is_some_and(|value| !matches!(*value, "0" | "no" | "false" | "off"))
        {
            return Err(invalid());
        }
        let socket_path = PathBuf::from(*fields.get("Socket").ok_or_else(invalid)?);
        if !socket_path.is_absolute() || socket_path.parent() != Some(parent) {
            return Err(invalid());
        }
        let socket_metadata = fs::symlink_metadata(&socket_path)?;
        if !socket_metadata.file_type().is_socket() || socket_metadata.uid() != metadata.uid() {
            return Err(invalid());
        }
        let pid = fields
            .get("PID")
            .ok_or_else(invalid)?
            .parse::<i32>()
            .map_err(|_| invalid())?;
        if pid <= 0 {
            return Err(invalid());
        }
        let deadline = fields
            .get("NotAfter")
            .unwrap_or(&"0")
            .parse()
            .map_err(|_| invalid())?;
        let message = fields.get("Message").ok_or_else(invalid)?.to_string();
        let socket = UnixDatagram::unbound()?;
        socket.connect(&socket_path)?;
        socket.set_nonblocking(true)?;
        let result = Self {
            path: path.into(),
            message,
            id: identity(&metadata),
            text,
            socket_path,
            socket_id: identity(&socket_metadata),
            socket,
            pid,
            deadline,
        };
        if !result.valid() {
            return Err(invalid());
        }
        Ok(result)
    }
    pub fn valid(&self) -> bool {
        let Ok((metadata, text)) = read(&self.path) else {
            return false;
        };
        let Ok(socket) = fs::symlink_metadata(&self.socket_path) else {
            return false;
        };
        identity(&metadata) == self.id
            && text == self.text
            && identity(&socket) == self.socket_id
            && (self.deadline == 0 || now().is_ok_and(|now| now < self.deadline))
            && unsafe { libc::kill(self.pid, 0) } == 0
    }
    pub fn reply(&self, answer: Option<&str>) -> io::Result<()> {
        if !self.valid() {
            return Err(invalid());
        }
        match answer {
            None => {
                self.socket.send(b"-")?;
            }
            Some(value) => {
                if value.contains('\0') || value.len() > 65534 {
                    return Err(invalid());
                }
                let mut vectors = [
                    libc::iovec {
                        iov_base: b"+".as_ptr().cast_mut().cast(),
                        iov_len: 1,
                    },
                    libc::iovec {
                        iov_base: value.as_ptr().cast_mut().cast(),
                        iov_len: value.len(),
                    },
                ];
                // sendmsg reads the two slices without copying the secret into a packet buffer.
                let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
                message.msg_iov = vectors.as_mut_ptr();
                message.msg_iovlen = vectors.len();
                let result = unsafe {
                    libc::sendmsg(
                        self.socket.as_raw_fd(),
                        &message,
                        libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
                    )
                };
                if result < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
        }
        Ok(())
    }
}
