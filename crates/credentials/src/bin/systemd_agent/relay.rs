//! One systemd Accept=yes connection. Only an ask.* basename crosses the
//! privilege boundary. The responder selects, connects and pins the socket.
use super::request::{MAX_PASSWORD_BYTES, Request, invalid};
use rustix::process::geteuid;
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::Duration,
};
use zeroize::Zeroizing;

pub const DIRECTORY: &str = "/run/systemd/ask-password";
const SOCKET: &str = "/run/keyveil-systemd-agent.sock";
const HANDSHAKE: Duration = Duration::from_secs(3);

pub fn run() -> io::Result<()> {
    if !geteuid().is_root() {
        return Err(invalid());
    }
    let stream = UnixStream::from(rustix::io::dup(io::stdin())?);
    serve(stream, Path::new(DIRECTORY))
}

pub fn connect(path: &Path) -> io::Result<Request> {
    let stream = UnixStream::connect(SOCKET)?;
    stream.set_read_timeout(Some(HANDSHAKE))?;
    stream.set_write_timeout(Some(HANDSHAKE))?;
    Request::via_relay(path, stream, 0)
}

pub fn check_name(name: &str) -> io::Result<()> {
    if !name.starts_with("ask.")
        || name.len() <= 4
        || name.len() > 255
        || name.contains(['/', '\0', '\n', '\r'])
    {
        return Err(invalid());
    }
    Ok(())
}

pub fn serve(mut stream: UnixStream, directory: &Path) -> io::Result<()> {
    stream.set_read_timeout(Some(HANDSHAKE))?;
    stream.set_write_timeout(Some(HANDSHAKE))?;
    let mut name = String::new();
    // Do not buffer the following secret in the line reader.
    BufReader::with_capacity(1, (&stream).take(256)).read_line(&mut name)?;
    let name = name.strip_suffix('\n').ok_or_else(invalid)?;
    check_name(name)?;
    let request = Request::load(&directory.join(name))?;
    stream.write_all(request.snapshot().as_bytes())?;

    stream.set_read_timeout(Some(Duration::from_secs(125)))?;
    let mut len = [0; 2];
    if stream.read(&mut len[..1])? == 0 {
        // Withdrawal, lock and loss of the display lease leave the query unanswered.
        return Ok(());
    }
    stream.read_exact(&mut len[1..])?;
    let size = usize::from(u16::from_be_bytes(len));
    receive_packet(stream, size, |answer| request.reply(answer))
}

fn receive_packet(
    mut stream: impl Read,
    size: usize,
    reply: impl FnOnce(Option<&str>) -> io::Result<()>,
) -> io::Result<()> {
    if !(1..=MAX_PASSWORD_BYTES + 1).contains(&size) {
        return Err(invalid());
    }
    let mut packet = Zeroizing::new(vec![0u8; size]);
    stream.read_exact(&mut packet)?;
    match packet.as_slice() {
        b"-" => reply(None),
        [b'+', value @ ..] => reply(Some(std::str::from_utf8(value).map_err(|_| invalid())?)),
        _ => Err(invalid()),
    }
}

#[cfg(test)]
#[path = "../../../tests/support/secret_allocation.rs"]
mod allocation;

#[cfg(test)]
mod tests {
    use super::*;

    struct ObservedPacket<'a> {
        data: &'a [u8],
        tracked: bool,
    }

    impl Read for ObservedPacket<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if !self.tracked {
                // receive_packet initializes the whole buffer even on short input.
                allocation::track(buf);
                self.tracked = true;
            }
            self.data.read(buf)
        }
    }

    #[test]
    fn relay_wipes_the_packet_on_success_withdrawal_and_failure() {
        drop(allocation::fixture());
        allocation::observed(false);
        for (data, size, expected, fail) in [
            (b"+abc".as_slice(), 4, Some(Some("abc")), false),
            (b"+abc", 4, Some(Some("abc")), true),
            (b"-", 1, Some(None), false),
            (b"+ab", 4, None, false),
            (b"+\xff", 2, None, false),
            (b"?abc", 4, None, false),
        ] {
            let reader = ObservedPacket {
                data,
                tracked: false,
            };
            let mut called = false;
            let result = receive_packet(reader, size, |answer| {
                assert!(allocation::pending());
                assert_eq!(Some(answer), expected);
                called = true;
                if fail {
                    Err(io::ErrorKind::BrokenPipe.into())
                } else {
                    Ok(())
                }
            });
            allocation::observed(true);
            assert_eq!(called, expected.is_some());
            assert_eq!(result.is_ok(), called && !fail);
        }
    }
}
