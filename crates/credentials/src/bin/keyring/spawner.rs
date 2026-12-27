//! A single-threaded process created before GCR/Rune initialization. Its only
//! input is an inherited socket; there is no executable mode for starting a UI.
use rustix::{
    net::{
        self, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags,
        SendAncillaryBuffer, SendAncillaryMessage, SendFlags,
    },
    process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal},
};
use std::{
    io::{self, IoSlice, IoSliceMut},
    mem::MaybeUninit,
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    sync::{Mutex, OnceLock},
    time::Duration,
};

static CHANNEL: OnceLock<Mutex<UnixStream>> = OnceLock::new();

pub struct Spawner {
    pid: libc::pid_t,
    process: OwnedFd,
}

impl Drop for Spawner {
    fn drop(&mut self) {
        let _ = pidfd_send_signal(&self.process, Signal::KILL);
        // SAFETY: this PID is our direct child and has not been reaped.
        unsafe {
            libc::waitpid(self.pid, std::ptr::null_mut(), 0);
        }
    }
}

pub struct Process {
    process: OwnedFd,
    #[cfg(test)]
    child: Option<std::process::Child>,
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = pidfd_send_signal(&self.process, Signal::KILL);
        #[cfg(test)]
        if let Some(child) = &mut self.child {
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
impl From<std::process::Child> for Process {
    fn from(child: std::process::Child) -> Self {
        let process = pidfd_open(
            Pid::from_raw(child.id() as i32).unwrap(),
            PidfdFlags::empty(),
        )
        .unwrap();
        Self {
            process,
            child: Some(child),
        }
    }
}

fn send(socket: &UnixStream, fd: &impl AsFd) -> io::Result<()> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    let descriptors = [fd.as_fd()];
    if !control.push(SendAncillaryMessage::ScmRights(&descriptors))
        || net::sendmsg(
            socket,
            &[IoSlice::new(&[1])],
            &mut control,
            SendFlags::NOSIGNAL,
        )? != 1
    {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    Ok(())
}

fn receive(socket: &UnixStream) -> io::Result<OwnedFd> {
    let mut marker = [0];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let message = net::recvmsg(
        socket,
        &mut [IoSliceMut::new(&mut marker)],
        &mut control,
        RecvFlags::CMSG_CLOEXEC,
    )?;
    let mut entries = control.drain();
    if message.bytes == 1
        && marker == [1]
        && !message
            .flags
            .intersects(ReturnFlags::CTRUNC | ReturnFlags::TRUNC)
        && let Some(RecvAncillaryMessage::ScmRights(mut descriptors)) = entries.next()
        && let Some(fd) = descriptors.next()
        && descriptors.next().is_none()
        && entries.next().is_none()
    {
        return Ok(fd);
    }
    Err(io::ErrorKind::InvalidData.into())
}

fn parent_death(parent: libc::pid_t) -> io::Result<()> {
    rustix::process::set_parent_process_death_signal(Some(Signal::KILL))?;
    // Check after setting PDEATHSIG to cover parent exit during initialization.
    if unsafe { libc::getppid() } != parent {
        return Err(io::ErrorKind::Interrupted.into());
    }
    Ok(())
}

/// Must be called once, before loading GCR or creating any runtime threads.
pub fn start() -> io::Result<Spawner> {
    if std::fs::read_dir("/proc/self/task")?.count() != 1 {
        return Err(io::Error::other(
            "Keyring spawner must precede thread initialization",
        ));
    }
    let (owner, server) = UnixStream::pair()?;
    owner.set_read_timeout(Some(Duration::from_secs(3)))?;
    owner.set_write_timeout(Some(Duration::from_secs(3)))?;
    let parent = unsafe { libc::getpid() };
    // SAFETY: main has initialized no libraries or threads at this point.
    let pid = unsafe { libc::fork() };
    if pid == -1 {
        return Err(io::Error::last_os_error());
    }
    if pid == 0 {
        drop(owner);
        let success = parent_death(parent).and_then(|()| serve(server)).is_ok();
        // SAFETY: never unwind or resume the broker in the forked process.
        unsafe {
            libc::_exit(if success { 0 } else { 1 });
        }
    }
    drop(server);
    let process = pidfd_open(
        Pid::from_raw(pid).ok_or(io::ErrorKind::InvalidData)?,
        PidfdFlags::empty(),
    )?;
    let guard = Spawner { pid, process };
    CHANNEL
        .set(Mutex::new(owner))
        .map_err(|_| io::ErrorKind::AlreadyExists)?;
    Ok(guard)
}

fn serve(control: UnixStream) -> io::Result<()> {
    // Children are addressed by pidfd and reaped by the kernel.
    unsafe {
        libc::signal(libc::SIGCHLD, libc::SIG_IGN);
    }
    loop {
        let socket = UnixStream::from(receive(&control)?);
        let parent = unsafe { libc::getpid() };
        // SAFETY: the spawner remains single-threaded and never initializes UI/GCR.
        let pid = unsafe { libc::fork() };
        if pid == -1 {
            return Err(io::Error::last_os_error());
        }
        if pid == 0 {
            drop(control);
            // UI code may create and wait for children of its own.
            unsafe {
                libc::signal(libc::SIGCHLD, libc::SIG_DFL);
            }
            let success = parent_death(parent)
                .and_then(|()| super::ui::run(socket))
                .is_ok();
            // SAFETY: the UI must never return to the spawner's request loop.
            unsafe {
                libc::_exit(if success { 0 } else { 1 });
            }
        }
        let process = pidfd_open(
            Pid::from_raw(pid).ok_or(io::ErrorKind::InvalidData)?,
            PidfdFlags::empty(),
        )?;
        send(&control, &process)?;
    }
}

pub fn launch(socket: &UnixStream) -> io::Result<Process> {
    let control = CHANNEL
        .get()
        .ok_or(io::ErrorKind::NotConnected)?
        .lock()
        .map_err(|_| io::ErrorKind::BrokenPipe)?;
    send(&control, socket)?;
    Ok(Process {
        process: receive(&control)?,
        #[cfg(test)]
        child: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn inherited_channel_preserves_independent_request_sockets() {
        let (parent, server) = UnixStream::pair().unwrap();
        let (mut first, request) = UnixStream::pair().unwrap();
        send(&parent, &request).unwrap();
        drop(request);
        let mut received = UnixStream::from(receive(&server).unwrap());
        received.write_all(b"one").unwrap();
        let mut bytes = [0; 3];
        first.read_exact(&mut bytes).unwrap();
        assert_eq!(bytes, *b"one");
        drop(first);
        assert_eq!(received.read(&mut bytes).unwrap(), 0);

        let (mut second, request) = UnixStream::pair().unwrap();
        send(&parent, &request).unwrap();
        drop(request);
        let mut received = UnixStream::from(receive(&server).unwrap());
        received.write_all(b"two").unwrap();
        second.read_exact(&mut bytes).unwrap();
        assert_eq!(bytes, *b"two");
    }

    #[test]
    fn channel_requires_exactly_one_descriptor() {
        let (mut parent, server) = UnixStream::pair().unwrap();
        parent.write_all(&[1]).unwrap();
        assert!(receive(&server).is_err());
    }
}
