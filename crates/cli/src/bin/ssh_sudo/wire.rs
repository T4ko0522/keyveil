//! One line per turn. Termination, pipelining, and partial frames are not approval.
use super::request::{INVALID, LIMIT};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::{
    io,
    os::fd::AsFd,
    time::{Duration, Instant},
};

pub fn pending(fd: &impl AsFd, timeout: Duration) -> io::Result<bool> {
    let mut fds = [PollFd::new(fd, PollFlags::IN)];
    let timeout = Timespec::try_from(timeout).map_err(|_| INVALID)?;
    Ok(poll(&mut fds, Some(&timeout))? != 0)
}

pub fn receive(fd: &impl AsFd, deadline: Instant) -> io::Result<String> {
    let mut buf = [0; LIMIT];
    let mut n = 0;
    while n < buf.len() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || !pending(fd, left)? {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let read = rustix::io::read(fd, &mut buf[n..])?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        n += read;
        if let Some(end) = buf[..n].iter().position(|b| *b == b'\n') {
            if end + 1 != n {
                return Err(INVALID.into());
            }
            return String::from_utf8(buf[..end].to_vec()).map_err(|_| INVALID.into());
        }
    }
    Err(INVALID.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, os::unix::net::UnixStream};
    #[test]
    fn no_approval_from_truncated_or_overlong_or_pipelined_frames() {
        for frame in [
            "approve".into(),
            "approve\napprove\n".into(),
            "x".repeat(LIMIT),
        ] {
            let (mut tx, rx) = UnixStream::pair().unwrap();
            tx.write_all(frame.as_bytes()).unwrap();
            drop(tx);
            assert!(receive(&rx, Instant::now() + Duration::from_secs(1)).is_err());
        }
    }
}
