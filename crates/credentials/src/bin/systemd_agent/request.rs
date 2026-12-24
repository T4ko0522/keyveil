use super::relay;
use keyveil_overlay::PasswordFeedback;
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    net::{SendAncillaryBuffer, SendFlags, sendmsg, sockopt::socket_peercred},
    process::{Pid, PidfdFlags, geteuid, pidfd_open},
};
use std::{
    fs::{self, OpenOptions},
    io::{self, IoSlice, Read, Write},
    os::fd::OwnedFd,
    os::unix::{
        fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
        net::{UnixDatagram, UnixStream},
    },
    path::{Path, PathBuf},
};

// systemd receives LINE_MAX + 1 bytes, including the leading status byte.
pub(super) const MAX_PASSWORD_BYTES: usize = 2048;

pub(super) fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid password request")
}
fn identity(m: &fs::Metadata) -> (u64, u64) {
    (m.dev(), m.ino())
}
fn owned(m: &fs::Metadata, uid: u32) -> bool {
    m.uid() == uid && m.mode() & 0o022 == 0
}
fn flag(value: Option<&str>) -> io::Result<bool> {
    match value.unwrap_or("0").to_ascii_lowercase().as_str() {
        "1" | "yes" | "true" | "on" => Ok(true),
        "0" | "no" | "false" | "off" => Ok(false),
        _ => Err(invalid()),
    }
}
fn read(path: &Path, uid: u32) -> io::Result<(fs::Metadata, String)> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !owned(&metadata, uid) || !metadata.is_file() || metadata.len() > 65536 {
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

enum Destination {
    Direct(UnixDatagram),
    System(UnixStream),
}

pub struct Request {
    path: PathBuf,
    text: String,
    id: (u64, u64),
    socket_path: PathBuf,
    socket_id: (u64, u64),
    destination: Destination,
    owner: u32,
    process: OwnedFd,
    deadline: u64,
    pub message: String,
    pub feedback: PasswordFeedback,
}
impl Request {
    pub fn load(path: &Path) -> io::Result<Self> {
        Self::open(path, geteuid().as_raw(), None)
    }
    pub fn via_relay(path: &Path, stream: UnixStream, owner: u32) -> io::Result<Self> {
        if socket_peercred(&stream)?.uid.as_raw() != owner {
            return Err(invalid());
        }
        Self::open(path, owner, Some(stream))
    }
    fn open(path: &Path, owner: u32, stream: Option<UnixStream>) -> io::Result<Self> {
        let parent = path.parent().ok_or_else(invalid)?;
        let directory = fs::symlink_metadata(parent)?;
        if !directory.is_dir() || !owned(&directory, owner) {
            return Err(invalid());
        }
        let (metadata, text) = read(path, owner)?;
        let mut section = false;
        let mut fields = std::collections::HashMap::new();
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                section = line == "[Ask]";
                continue;
            }
            if section
                && let Some((key, value)) = line.split_once('=')
                && matches!(
                    key.trim(),
                    "Socket" | "PID" | "NotAfter" | "Message" | "Silent" | "Echo" | "Id"
                )
                && fields.insert(key.trim(), value.trim()).is_some()
            {
                return Err(invalid());
            }
        }
        let feedback = match (
            flag(fields.get("Silent").copied())?,
            flag(fields.get("Echo").copied())?,
        ) {
            (true, _) => PasswordFeedback::Silent,
            (false, true) => PasswordFeedback::Echo,
            (false, false) => PasswordFeedback::Masked,
        };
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
        let process = pidfd_open(Pid::from_raw(pid).ok_or_else(invalid)?, PidfdFlags::empty())?;
        let deadline = fields
            .get("NotAfter")
            .unwrap_or(&"0")
            .parse()
            .map_err(|_| invalid())?;
        let message = fields
            .get("Message")
            .filter(|value| !value.is_empty())
            .or_else(|| fields.get("Id"))
            .copied()
            .unwrap_or_default()
            .to_owned();
        let destination = if let Some(stream) = stream {
            Destination::System(stream)
        } else {
            let socket = UnixDatagram::unbound()?;
            socket.connect(&socket_path)?;
            socket.set_nonblocking(true)?;
            Destination::Direct(socket)
        };
        let result = Self {
            path: path.into(),
            message,
            feedback,
            id: identity(&metadata),
            text,
            socket_path,
            socket_id: identity(&socket_metadata),
            destination,
            owner,
            process,
            deadline,
        };
        if let Destination::System(stream) = &result.destination {
            let mut stream = stream;
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or_else(invalid)?;
            relay::check_name(name)?;
            writeln!(stream, "{name}")?;
            // The privileged responder and UI must see exactly the same request.
            let expected = result.snapshot();
            let mut received = vec![0u8; expected.len()];
            stream.read_exact(&mut received)?;
            if received != expected.as_bytes() {
                return Err(invalid());
            }
        }
        if !result.valid() {
            return Err(invalid());
        }
        Ok(result)
    }
    pub fn matches(&self, file: &fs::Metadata) -> bool {
        identity(file) == self.id
    }
    pub fn snapshot(&self) -> String {
        let (dev, ino) = self.id;
        let (socket_dev, socket_ino) = self.socket_id;
        format!(
            "{dev} {ino} {socket_dev} {socket_ino} {}\n{}",
            self.text.len(),
            self.text
        )
    }
    pub fn valid(&self) -> bool {
        let Ok((metadata, text)) = read(&self.path, self.owner) else {
            return false;
        };
        let Ok(socket) = fs::symlink_metadata(&self.socket_path) else {
            return false;
        };
        let mut fds = [
            PollFd::new(&self.process, PollFlags::IN),
            match &self.destination {
                Destination::System(stream) => PollFd::new(stream, PollFlags::IN),
                Destination::Direct(socket) => PollFd::new(socket, PollFlags::empty()),
            },
        ];
        identity(&metadata) == self.id
            && text == self.text
            && identity(&socket) == self.socket_id
            && (self.deadline == 0 || now().is_ok_and(|now| now < self.deadline))
            && socket.uid() == self.owner
            && matches!(poll(&mut fds, Some(&Timespec::default())), Ok(0))
    }
    pub fn reply(&self, answer: Option<&str>) -> io::Result<()> {
        if !self.valid() {
            return Err(invalid());
        }
        let (prefix, value) = match answer {
            None => (b"-", ""),
            Some(value) if !value.contains('\0') && value.len() <= MAX_PASSWORD_BYTES => {
                (b"+", value)
            }
            Some(_) => return Err(invalid()),
        };
        match &self.destination {
            Destination::Direct(socket) => {
                // Keep the secret in its original allocation until the single datagram is sent.
                sendmsg(
                    socket,
                    &[IoSlice::new(prefix), IoSlice::new(value.as_bytes())],
                    &mut SendAncillaryBuffer::default(),
                    SendFlags::DONTWAIT | SendFlags::NOSIGNAL,
                )?;
            }
            Destination::System(stream) => {
                let mut stream = stream;
                stream.write_all(&((1 + value.len()) as u16).to_be_bytes())?;
                stream.write_all(prefix)?;
                stream.write_all(value.as_bytes())?;
            }
        }
        Ok(())
    }
}
