use super::super::{ResultView, Snapshot};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};

// Private, length-delimited frames. Neither invocation nor preview goes to keyveild.
const LIMIT: usize = 4 * 1024 * 1024;

pub(super) fn read<T: DeserializeOwned>(stream: &mut impl Read) -> io::Result<T> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let n = u32::from_be_bytes(length) as usize;
    if !(1..=LIMIT).contains(&n) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; n];
    stream.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}

pub(super) fn write(stream: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > LIMIT {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    stream.write_all(&(bytes.len() as u32).to_be_bytes())?;
    stream.write_all(&bytes)
}

// Once the UI is live, the entire control frame must fit in a single
// time budget, including a fragmented length prefix.
pub(super) fn control(stream: &mut UnixStream) -> io::Result<Request> {
    struct Input<'a>(&'a mut UnixStream, Instant);
    impl Read for Input<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let remaining = self
                .1
                .checked_duration_since(Instant::now())
                .ok_or(io::ErrorKind::TimedOut)?;
            self.0.set_read_timeout(Some(remaining))?;
            self.0.read(buf)
        }
    }
    read(&mut Input(stream, Instant::now() + Duration::from_millis(150)).take(4096))
}

#[derive(Serialize, Deserialize)]
pub(super) enum Request {
    Inspect(Option<keyveil_daemon::Status>),
    Present(u64),
    Commit { generation: u64, terminal: i32 },
    Focus,
    Running,
    Finished(ResultView),
}

#[derive(Serialize, Deserialize)]
pub(super) enum Reply {
    Ready,
    Snapshot(Snapshot),
    Presented(bool),
    Committed(bool),
    Rendered,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_stalled_frame_does_not_block_revocation() {
        let (mut sender, mut receiver) = UnixStream::pair().unwrap();
        sender.write_all(&[0, 0]).unwrap();
        let since = Instant::now();
        assert!(control(&mut receiver).is_err());
        assert!(since.elapsed() < Duration::from_secs(1));
    }
    #[test]
    fn reject_unbounded_or_incomplete_requests_before_rendering() {
        for payload in [
            &u32::MAX.to_be_bytes()[..],
            &[0, 0, 0, 0],
            &[0, 0, 0, 5, b'1'],
        ] {
            assert!(read::<u8>(&mut &*payload).is_err());
        }
        let mut stream = vec![];
        write(&mut stream, &42u8).unwrap();
        assert_eq!(read::<u8>(&mut &stream[..]).unwrap(), 42);
    }
}
