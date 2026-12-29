//! P22 checks the connected peer independently of how the desktop was started.
#![forbid(unsafe_code)]

use nix::sys::socket::{
    getsockopt,
    sockopt::{PeerCredentials, PeerPidfd},
};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::{CWD, Dir, Mode, OFlags, ResolveFlags, openat2},
    net::{self, AddressFamily, SocketAddrUnix, SocketFlags, SocketType},
};
use std::{
    ffi::CStr,
    fs::{self, File, Metadata},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileTypeExt, MetadataExt},
            net::UnixStream,
        },
    },
    path::Path,
};

const SOCKET: &str = "socket-unavailable";
const CONNECT: &str = "connect-failed";

pub(super) fn discover(
    directory: &Path,
    uid: u32,
    executable: &Path,
) -> Result<UnixStream, &'static str> {
    let trusted = keyveil_core::executable::pin(executable).map_err(|_| "untrusted-executable")?;
    select(directory, uid, &trusted)
}

fn identity(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

fn select(directory: &Path, uid: u32, trusted: &File) -> Result<UnixStream, &'static str> {
    let executable = identity(&trusted.metadata().map_err(|_| "untrusted-executable")?);
    let directory = File::from(
        openat2(
            CWD,
            directory,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )
        .map_err(|_| SOCKET)?,
    );
    if directory.metadata().map_err(|_| SOCKET)?.uid() != uid {
        return Err(SOCKET);
    }
    let entries = Dir::read_from(&directory).map_err(|_| SOCKET)?;
    let mut selected = None;
    let mut candidates = 0;
    for (index, entry) in entries.enumerate() {
        if index >= 4096 {
            return Err("discovery-limit");
        }
        let entry = entry.map_err(|_| SOCKET)?;
        let name = entry.file_name();
        let Some(number) = name.to_bytes().strip_prefix(b"wayland-") else {
            continue;
        };
        if number.is_empty() || !number.iter().all(u8::is_ascii_digit) {
            continue;
        }
        candidates += 1;
        if candidates > 32 {
            return Err("discovery-limit");
        }
        let Some(stream) = connect(&directory, name, uid)? else {
            continue;
        };
        if !matches_peer(&stream, uid, executable)? {
            continue;
        }
        if selected.is_some() {
            return Err("ambiguous-display");
        }
        selected = Some(stream);
    }
    let stream = selected.ok_or(SOCKET)?;
    if !matches_peer(&stream, uid, executable)? {
        return Err("peer-executable");
    }
    stream.set_nonblocking(false).map_err(|_| CONNECT)?;
    Ok(stream)
}

fn connect(directory: &File, name: &CStr, uid: u32) -> Result<Option<UnixStream>, &'static str> {
    let pin = || {
        openat2(
            directory,
            name,
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::BENEATH | ResolveFlags::NO_XDEV,
        )
        .map(File::from)
        .map_err(|_| SOCKET)
    };
    let socket = pin()?;
    let metadata = socket.metadata().map_err(|_| SOCKET)?;
    if !metadata.file_type().is_socket() || metadata.uid() != uid {
        return Ok(None);
    }
    let address = SocketAddrUnix::new(format!("/proc/self/fd/{}", socket.as_raw_fd()))
        .map_err(|_| CONNECT)?;
    let stream = UnixStream::from(
        net::socket_with(
            AddressFamily::UNIX,
            SocketType::STREAM,
            SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
            None,
        )
        .map_err(|_| CONNECT)?,
    );
    net::connect(&stream, &address).map_err(|_| CONNECT)?;
    let current = pin()?.metadata().map_err(|_| CONNECT)?;
    if current.uid() != uid || identity(&current) != identity(&metadata) {
        return Err(CONNECT);
    }
    Ok(Some(stream))
}

fn matches_peer(
    stream: &UnixStream,
    uid: u32,
    executable: (u64, u64),
) -> Result<bool, &'static str> {
    let peer = getsockopt(stream, PeerCredentials).map_err(|_| "peer-credentials")?;
    if peer.uid() != uid {
        return Ok(false);
    }
    if peer.pid() <= 0 {
        return Err("peer-credentials");
    }
    let pidfd = getsockopt(stream, PeerPidfd).map_err(|_| "peer-pidfd")?;
    let running =
        fs::metadata(format!("/proc/{}/exe", peer.pid())).map_err(|_| "peer-executable")?;
    // Check the kernel's original peer after looking up its numeric PID,
    // even when we intend to exclude this candidate as a different binary.
    let mut fds = [
        PollFd::new(&pidfd, PollFlags::IN),
        PollFd::new(stream, PollFlags::RDHUP),
    ];
    if poll(
        &mut fds,
        Some(&Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        }),
    ) != Ok(0)
    {
        return Err("peer-disconnected");
    }
    Ok(identity(&running) == executable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::{fs::symlink, net::UnixListener};

    #[test]
    fn only_a_numbered_socket_of_the_pinned_binary_is_selected() {
        let dir = tempfile::tempdir().unwrap();
        let uid = rustix::process::geteuid().as_raw();
        let executable = File::open("/proc/self/exe").unwrap();
        let path = dir.path().join("wayland-42");
        let _listener = UnixListener::bind(&path).unwrap();
        let _lock = UnixListener::bind(dir.path().join("wayland-42.lock")).unwrap();
        symlink(&path, dir.path().join("wayland-0")).unwrap();
        let stream = select(dir.path(), uid, &executable).unwrap();
        assert!(
            !rustix::fs::fcntl_getfl(&stream)
                .unwrap()
                .contains(rustix::fs::OFlags::NONBLOCK)
        );
        assert_eq!(
            discover(dir.path(), uid, Path::new("/bin/sh")).unwrap_err(),
            "socket-unavailable"
        );
    }

    #[test]
    fn an_unreachable_or_second_matching_socket_blocks_selection() {
        let dir = tempfile::tempdir().unwrap();
        let uid = rustix::process::geteuid().as_raw();
        let executable = File::open("/proc/self/exe").unwrap();
        let _first = UnixListener::bind(dir.path().join("wayland-1")).unwrap();
        let other = dir.path().join("wayland-2");
        let listener = UnixListener::bind(&other).unwrap();
        rustix::net::listen(&listener, 0).unwrap();
        let _queued = UnixStream::connect(&other).unwrap();
        assert_eq!(
            select(dir.path(), uid, &executable).unwrap_err(),
            "connect-failed"
        );
        listener.accept().unwrap();
        assert_eq!(
            select(dir.path(), uid, &executable).unwrap_err(),
            "ambiguous-display"
        );
    }

    #[test]
    fn too_many_candidates_leave_uniqueness_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let uid = rustix::process::geteuid().as_raw();
        let executable = File::open("/proc/self/exe").unwrap();
        let _listener = UnixListener::bind(dir.path().join("wayland-42")).unwrap();
        for number in 0..32 {
            fs::write(dir.path().join(format!("wayland-{number}")), []).unwrap();
        }
        assert_eq!(
            select(dir.path(), uid, &executable).unwrap_err(),
            "discovery-limit"
        );
    }
}
