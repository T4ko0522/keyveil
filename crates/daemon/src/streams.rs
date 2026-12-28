//! Transfer an exact descriptor count, separately from the request metadata.
use rustix::net::{
    self, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags,
};
use std::{
    io::{self, IoSlice, IoSliceMut},
    mem::MaybeUninit,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::net::UnixStream,
    },
    process::Stdio,
};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid descriptor message")
}

pub fn send(socket: &UnixStream) -> io::Result<()> {
    let stdout = io::stdout();
    let stderr = io::stderr();
    send_pair(socket, stdout.as_fd(), stderr.as_fd())
}

pub fn send_one(socket: &UnixStream, fd: BorrowedFd<'_>) -> io::Result<()> {
    send_fds(socket, &[fd], &[1])
}

pub fn send_pair(
    socket: &UnixStream,
    first: BorrowedFd<'_>,
    second: BorrowedFd<'_>,
) -> io::Result<()> {
    send_fds(socket, &[first, second], &[1])
}
fn send_fds(socket: &UnixStream, fds: &[BorrowedFd<'_>], data: &[u8]) -> io::Result<()> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(8))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    if !control.push(SendAncillaryMessage::ScmRights(fds)) {
        return Err(invalid());
    }
    let count = net::sendmsg(
        socket,
        &[IoSlice::new(data)],
        &mut control,
        SendFlags::NOSIGNAL,
    )?;
    if count != data.len() {
        return Err(io::Error::new(
            io::ErrorKind::WriteZero,
            "incomplete descriptor message",
        ));
    }
    Ok(())
}

pub fn receive(socket: &UnixStream) -> io::Result<(Stdio, Stdio)> {
    let (out, err) = receive_fds(socket)?;
    Ok((out.into(), err.into()))
}
pub fn receive_fds(socket: &UnixStream) -> io::Result<(OwnedFd, OwnedFd)> {
    let [out, err] = receive_exact(socket)?;
    Ok((out, err))
}

pub fn receive_one(socket: &UnixStream) -> io::Result<OwnedFd> {
    let [fd] = receive_exact(socket)?;
    Ok(fd)
}

fn receive_exact<const N: usize>(socket: &UnixStream) -> io::Result<[OwnedFd; N]> {
    let mut data = [0; 2];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(3))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let message = net::recvmsg(
        socket,
        &mut [IoSliceMut::new(&mut data)],
        &mut control,
        RecvFlags::CMSG_CLOEXEC,
    )?;
    let mut fds = Vec::new();
    let mut unexpected = false;
    for entry in control.drain() {
        match entry {
            RecvAncillaryMessage::ScmRights(rights) => fds.extend(rights),
            _ => unexpected = true,
        }
    }
    if message.bytes != 1
        || data[0] != 1
        || unexpected
        || message
            .flags
            .intersects(ReturnFlags::CTRUNC | ReturnFlags::TRUNC)
    {
        return Err(invalid());
    }
    fds.try_into().map_err(|_| invalid())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    #[test]
    fn single_response_pipe_cannot_be_exchanged_for_an_output_pair() {
        let (a, b) = UnixStream::pair().unwrap();
        let (reader, writer) = io::pipe().unwrap();
        send_one(&a, writer.as_fd()).unwrap();
        assert!(receive_fds(&b).is_err());
        send_pair(&a, reader.as_fd(), writer.as_fd()).unwrap();
        assert!(receive_one(&b).is_err());
        send_one(&a, writer.as_fd()).unwrap();
        assert!(receive_one(&b).is_ok());
    }

    #[test]
    fn transferred_outputs_are_ordered_writable_and_close_on_exec() {
        let (sender, receiver) = UnixStream::pair().unwrap();
        let (mut out_reader, out_writer) = UnixStream::pair().unwrap();
        let (mut err_reader, err_writer) = UnixStream::pair().unwrap();
        send_fds(&sender, &[out_writer.as_fd(), err_writer.as_fd()], &[1]).unwrap();
        let (out, err) = receive_fds(&receiver).unwrap();
        for fd in [&out, &err] {
            assert!(
                rustix::io::fcntl_getfd(fd)
                    .unwrap()
                    .contains(rustix::io::FdFlags::CLOEXEC)
            );
        }
        let mut out = std::fs::File::from(out);
        let mut err = std::fs::File::from(err);
        out.write_all(b"o").unwrap();
        err.write_all(b"e").unwrap();
        let mut byte = [0];
        out_reader.read_exact(&mut byte).unwrap();
        assert_eq!(byte, *b"o");
        err_reader.read_exact(&mut byte).unwrap();
        assert_eq!(byte, *b"e");
    }
    #[test]
    fn missing_extra_and_truncated_descriptors_are_rejected() {
        let f = std::fs::File::open("/dev/null").unwrap();
        for count in [0, 1, 3, 4, 8] {
            let (sender, receiver) = UnixStream::pair().unwrap();
            send_fds(&sender, &vec![f.as_fd(); count], &[1]).unwrap();
            assert!(receive(&receiver).is_err(), "accepted {count} descriptors");
        }
    }
    #[test]
    fn incorrect_marker_and_excess_payload_are_rejected() {
        let f = std::fs::File::open("/dev/null").unwrap();
        for data in [vec![2], vec![1, 0]] {
            let (sender, receiver) = UnixStream::pair().unwrap();
            send_fds(&sender, &[f.as_fd(), f.as_fd()], &data).unwrap();
            assert!(receive(&receiver).is_err());
        }
    }
    #[test]
    fn eof_is_rejected() {
        let (sender, receiver) = UnixStream::pair().unwrap();
        drop(sender);
        assert!(receive(&receiver).is_err());
    }
    #[test]
    fn public_sender_transfers_two_descriptors() {
        let (sender, receiver) = UnixStream::pair().unwrap();
        send(&sender).unwrap();
        receive(&receiver).unwrap();
    }
}
