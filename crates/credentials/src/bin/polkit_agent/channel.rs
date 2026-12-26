//! A capability for one conversation, transferred over an inherited socket.
use rustix::net::{
    self, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags,
};
use std::{
    io::{self, IoSlice, IoSliceMut, Read},
    mem::MaybeUninit,
    os::{fd::AsFd, unix::net::UnixStream},
};

pub fn channel(broker: &UnixStream) -> io::Result<UnixStream> {
    let (parent, child) = UnixStream::pair()?;
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    let fds = [child.as_fd()];
    if !control.push(SendAncillaryMessage::ScmRights(&fds))
        || net::sendmsg(
            broker,
            &[IoSlice::new(&[1])],
            &mut control,
            SendFlags::NOSIGNAL | SendFlags::DONTWAIT,
        )? != 1
    {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    Ok(parent)
}

pub fn receive(broker: &UnixStream) -> io::Result<UnixStream> {
    let mut marker = [0];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let message = net::recvmsg(
        broker,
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
        && let Some(RecvAncillaryMessage::ScmRights(mut rights)) = entries.next()
        && let Some(fd) = rights.next()
        && rights.next().is_none()
        && entries.next().is_none()
    {
        return Ok(fd.into());
    }
    Err(io::ErrorKind::InvalidData.into())
}

pub fn cancelled(socket: &UnixStream) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let mut fds = [PollFd::new(socket, PollFlags::IN)];
    !matches!(poll(&mut fds, Some(&Timespec::default())), Ok(0))
}

pub fn authorized(mut socket: &UnixStream) -> io::Result<bool> {
    let mut result = [0];
    socket.read_exact(&mut result)?;
    Ok(result == [1])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn consecutive_sessions_have_independent_cancellation_and_results() {
        let (agent, broker) = UnixStream::pair().unwrap();
        let first = channel(&agent).unwrap();
        let mut old = receive(&broker).unwrap();
        let second = channel(&agent).unwrap();
        let mut current = receive(&broker).unwrap();
        drop(first);
        assert!(cancelled(&old));
        assert!(!cancelled(&current));
        assert!(old.write_all(&[1]).is_err());
        current.write_all(&[0]).unwrap();
        assert!(!authorized(&second).unwrap());
    }

    #[test]
    fn disconnect_and_unknown_result_never_authorize() {
        let (parent, mut child) = UnixStream::pair().unwrap();
        child.write_all(&[2]).unwrap();
        drop(child);
        assert!(!authorized(&parent).unwrap());
        assert!(authorized(&parent).is_err());
    }
}
