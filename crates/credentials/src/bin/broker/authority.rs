use keyveil_credentials::managed::DENIED;
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    net::sockopt::socket_peercred,
    process::{Pid, PidfdFlags, geteuid, pidfd_open},
};
use std::{
    fs, io,
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    time::Duration,
};

pub(super) fn settings<T: serde::de::DeserializeOwned>(path: &str) -> io::Result<T> {
    use std::{io::Read, os::unix::fs::MetadataExt};
    let file = fs::File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != 0 || meta.mode() & 0o022 != 0 || meta.len() > 1024 * 1024 {
        return Err(DENIED.into());
    }
    Ok(serde_json::from_reader(file.take(1024 * 1024))?)
}

pub(super) fn ready(fd: &impl AsFd, flags: PollFlags) -> io::Result<PollFlags> {
    let mut pollfd = [PollFd::new(fd, flags)];
    poll(&mut pollfd, Some(&Timespec::default()))?;
    Ok(pollfd[0].revents())
}

pub(super) fn connected(socket: &UnixStream) -> bool {
    ready(socket, PollFlags::RDHUP).is_ok_and(|e| e.is_empty())
}

pub(super) struct Process {
    id: u32,
    fd: OwnedFd,
}

impl Process {
    pub(super) fn new(id: u32) -> io::Result<Self> {
        let pid = Pid::from_raw(i32::try_from(id).map_err(|_| DENIED)?)
            .filter(|p| p.as_raw_nonzero().get() > 1)
            .ok_or(DENIED)?;
        let fd = pidfd_open(pid, PidfdFlags::empty())?;
        Ok(Self { id, fd })
    }

    pub(super) fn service(name: &str) -> io::Result<Self> {
        use zbus::{OwnedObjectPath, Proxy};
        let timeout = Duration::from_secs(1);
        let id = keyveil_core::host::bus_with_timeout(
            async {
                let bus = zbus::connection::Builder::address(
                    "unix:path=/run/dbus/system_bus_socket".parse::<zbus::Address>()?,
                )
                .method_timeout(timeout)
                .build()
                .await?;
                let manager = Proxy::new(
                    &bus,
                    "org.freedesktop.systemd1",
                    "/org/freedesktop/systemd1",
                    "org.freedesktop.systemd1.Manager",
                )
                .await?;
                let path: OwnedObjectPath = manager.call("GetUnit", &(name,)).await?;
                let service = Proxy::new(
                    &bus,
                    "org.freedesktop.systemd1",
                    path,
                    "org.freedesktop.systemd1.Service",
                )
                .await?;
                service.get_property::<u32>("MainPID").await
            },
            timeout,
        )
        .map_err(|_| DENIED)?;
        Self::new(id)
    }

    pub(super) fn live(&self) -> bool {
        ready(&self.fd, PollFlags::IN).is_ok_and(|p| p.is_empty())
    }

    pub(super) fn matches(&self, stream: &UnixStream) -> bool {
        socket_peercred(stream).is_ok_and(|peer| {
            peer.pid.as_raw_nonzero().get() as u32 == self.id && peer.uid == geteuid()
        }) && self.live()
    }

    pub(super) fn issued(&self, stream: &UnixStream) -> io::Result<bool> {
        let peer = socket_peercred(stream)?;
        if peer.uid != geteuid() {
            return Ok(false);
        }
        let proc = fs::read_to_string(format!("/proc/{}/status", peer.pid.as_raw_nonzero()))?;
        let parent = proc
            .lines()
            .find_map(|line| line.strip_prefix("PPid:")?.trim().parse::<u32>().ok());
        Ok(parent == Some(self.id) && self.live())
    }
}

/// A permit lives only on the renderer's private connection.
#[derive(Default)]
pub(super) struct Permit(bool);
impl Permit {
    pub(super) fn consume(&mut self, live: bool) -> bool {
        !std::mem::replace(&mut self.0, true) && live
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_response_cannot_be_replayed_or_revived() {
        for live in [true, false] {
            let mut permit = Permit::default();
            assert_eq!(permit.consume(live), live);
            assert!(!permit.consume(true));
        }
    }
}
