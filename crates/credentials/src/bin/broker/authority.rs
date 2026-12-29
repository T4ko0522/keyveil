use keyveil_credentials::managed::DENIED;
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    net::sockopt::socket_peercred,
    process::{Pid, PidfdFlags, Signal, geteuid, pidfd_open, pidfd_send_signal},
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
    use std::io::Read;
    let file = keyveil_core::executable::open_config(std::path::Path::new(path))?;
    if file.metadata()?.len() > 1024 * 1024 {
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

    pub(super) fn notify_resize(&self) {
        // A concurrent exit must still report the child's own status.
        let _ = pidfd_send_signal(&self.fd, Signal::WINCH);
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
        Ok(parent(peer.pid.as_raw_nonzero().get() as u32)? == self.id && self.live())
    }

    /// Git runs its HTTPS transport and pre-receive hook in child processes.
    /// Walk only a bounded, still-live chain in this operation's service UID.
    pub(super) fn descendant(&self, stream: &UnixStream) -> io::Result<bool> {
        let peer = socket_peercred(stream)?;
        if peer.uid != geteuid() {
            return Ok(false);
        }
        let mut id = peer.pid.as_raw_nonzero().get() as u32;
        let mut chain = Vec::new();
        for _ in 0..8 {
            chain.push(Self::new(id)?);
            id = parent(id)?;
            if id == self.id {
                return Ok(self.live() && chain.iter().all(Process::live));
            }
            if id <= 1 {
                break;
            }
        }
        Ok(false)
    }
}

fn parent(id: u32) -> io::Result<u32> {
    let proc = fs::read_to_string(format!("/proc/{id}/status"))?;
    let uid = proc.lines().find_map(|l| {
        l.strip_prefix("Uid:")?
            .split_whitespace()
            .nth(1)?
            .parse::<u32>()
            .ok()
    });
    if uid != Some(geteuid().as_raw()) {
        return Err(DENIED.into());
    }
    proc.lines()
        .find_map(|line| line.strip_prefix("PPid:")?.trim().parse::<u32>().ok())
        .ok_or_else(|| DENIED.into())
}

/// A permit lives only on the renderer's private connection.
#[derive(Default)]
pub(super) struct Permit(bool);
impl Permit {
    pub(super) fn consume(
        &mut self,
        verify_issuer: impl FnOnce() -> bool,
        revalidate_display: impl FnOnce() -> bool,
        live: impl FnOnce() -> bool,
    ) -> bool {
        // Issuer verification can block. Drain the display events after
        // that wait, then check endpoints and deadlines without another RPC.
        !std::mem::replace(&mut self.0, true) && verify_issuer() && revalidate_display() && live()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_response_cannot_be_replayed_or_revived() {
        for live in [true, false] {
            let mut permit = Permit::default();
            assert_eq!(permit.consume(|| true, || true, || live), live);
            assert!(!permit.consume(|| true, || true, || true));
        }
    }

    #[test]
    fn a_lock_during_issuer_verification_or_a_disconnect_during_display_lookup_retires_the_permit()
    {
        use std::cell::Cell;
        let live = Cell::new(true);
        let interrupt = || {
            live.set(false);
            true
        };
        let mut locked = Permit::default();
        assert!(!locked.consume(interrupt, || live.get(), || true));
        live.set(true);
        assert!(!locked.consume(|| true, || true, || true));
        let mut disconnected = Permit::default();
        assert!(!disconnected.consume(|| true, interrupt, || live.get()));
        assert!(!disconnected.consume(|| true, || true, || true));
    }
}
