//! Rune's quit state is process-global. Fork only from a single-threaded
//! broker, before D-Bus, GLib, Rune or any request data enters that process.
use super::{channel, native};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    sync::Arc,
    time::Duration,
};
use zeroize::Zeroizing;

const MAX_FRAME: usize = 64 * 1024;

// Forked children must not flush inherited IO or run the parent's atexit
// handlers. _exit terminates every thread without borrowing any Rust data.
fn terminate(status: i32) -> ! {
    // SAFETY: _exit accepts every int status and never returns.
    unsafe { libc::_exit(status) }
}

/// # Safety
/// Called once at startup, before any other threads or native runtimes.
pub unsafe fn start() -> io::Result<UnixStream> {
    let (agent, broker) = UnixStream::pair()?;
    // SAFETY: the caller has not started threads or initialized native
    // runtimes. The broker remains in that state until it forks each worker.
    match unsafe { libc::fork() } {
        -1 => Err(io::Error::last_os_error()),
        0 => {
            drop(agent);
            while let Ok(socket) = channel::receive(&broker) {
                // SAFETY: this loop never starts threads or loads the UI.
                match unsafe { libc::fork() } {
                    -1 => continue,
                    0 => {
                        drop(broker);
                        let ok = converse(&socket).unwrap_or(false);
                        let _ = (&socket).write_all(&[u8::from(ok)]);
                        terminate(0)
                    }
                    pid => {
                        drop(socket);
                        while let Err(error) = rustix::process::waitpid(
                            rustix::process::Pid::from_raw(pid),
                            rustix::process::WaitOptions::empty(),
                        ) {
                            if error != rustix::io::Errno::INTR {
                                terminate(1)
                            }
                        }
                    }
                }
            }
            terminate(0)
        }
        _ => {
            drop(broker);
            Ok(agent)
        }
    }
}

pub(super) fn valid_cookie(cookie: &str) -> bool {
    (1..=8192).contains(&cookie.len()) && !cookie.contains(['\0', '\n', '\r'])
}

// One private socket per session. Keep the cookie outside JSON so the
// decoder never unescapes it into an unprotected scratch buffer.
fn encode(users: &[u32], cookie: &str, context: &str) -> Option<Zeroizing<Vec<u8>>> {
    if !valid_cookie(cookie) || !(1..=256).contains(&users.len()) || context.len() > MAX_FRAME {
        return None;
    }
    // A growing Vec could free an earlier copy of the cookie before wiping it.
    // Serialize into the bounded slice, including the JSON escaping overhead.
    let mut frame = Zeroizing::new(vec![0; MAX_FRAME]);
    let mut rest = frame.as_mut_slice();
    rest.write_all(&u16::try_from(cookie.len()).ok()?.to_be_bytes())
        .ok()?;
    rest.write_all(cookie.as_bytes()).ok()?;
    serde_json::to_writer(&mut rest, &(users, context)).ok()?;
    let used = MAX_FRAME - rest.len();
    frame.truncate(used);
    Some(frame)
}

fn decode(frame: &[u8]) -> Option<(Vec<u32>, &str, String)> {
    if frame.len() > MAX_FRAME {
        return None;
    }
    let (header, body) = frame.split_first_chunk::<2>()?;
    let (bytes, metadata) = body.split_at_checked(usize::from(u16::from_be_bytes(*header)))?;
    let cookie = std::str::from_utf8(bytes).ok()?;
    if !valid_cookie(cookie) {
        return None;
    }
    let (users, context): (Vec<u32>, String) = serde_json::from_slice(metadata).ok()?;
    (1..=256)
        .contains(&users.len())
        .then_some((users, cookie, context))
}

// Only the authority's request travels to the child. Its answer goes directly
// to libpolkit-agent. Neither an executable entry point nor a named socket exists.
pub fn request(
    mut socket: &UnixStream,
    users: &[u32],
    cookie: Zeroizing<String>,
    context: &str,
) -> io::Result<bool> {
    let Some(frame) = encode(users, &cookie, context) else {
        return Ok(false);
    };
    drop(cookie);
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    socket.write_all(&(frame.len() as u32).to_be_bytes())?;
    socket.write_all(&frame)?;
    drop(frame);
    channel::authorized(socket)
}

fn read_frame(mut source: impl Read) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut len = [0; 4];
    source.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = Zeroizing::new(vec![0; len]);
    source.read_exact(&mut data)?;
    Ok(data)
}

fn converse(socket: &UnixStream) -> io::Result<bool> {
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    let data = read_frame(socket)?;
    let Some((users, cookie, context)) = decode(&data) else {
        return Ok(false);
    };
    let cookie = Zeroizing::new(cookie.to_owned());
    drop(data);
    if channel::cancelled(socket) {
        return Ok(false);
    }
    Ok(native::authenticate(&users, cookie, context, Arc::new(socket.try_clone()?)).is_ok())
}

#[cfg(test)]
#[path = "../../../tests/support/secret_allocation.rs"]
mod allocation;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_cookie_is_wiped_even_if_metadata_is_invalid() {
        drop(allocation::fixture());
        allocation::observed(false);
        for valid in [true, false] {
            let mut frame = encode(&[1], "dummy\\\"", "question").unwrap();
            allocation::track(&frame);
            if !valid {
                *frame.last_mut().unwrap() = 0;
            }
            assert_eq!(decode(&frame).is_some(), valid);
            assert!(allocation::pending());
            drop(frame);
            allocation::observed(true);
        }
        received_cookie_is_wiped_after_complete_or_interrupted_frame();
    }

    fn received_cookie_is_wiped_after_complete_or_interrupted_frame() {
        struct Observed<'a> {
            bytes: &'a [u8],
            reads: usize,
        }
        impl Read for Observed<'_> {
            fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
                if self.reads == 1 {
                    allocation::track(output);
                }
                self.reads += 1;
                self.bytes.read(output)
            }
        }
        for complete in [true, false] {
            let frame = encode(&[1000], "fixture-cookie", "challenge").unwrap();
            let mut wire = (frame.len() as u32).to_be_bytes().to_vec();
            wire.extend_from_slice(&frame);
            if !complete {
                wire.truncate(wire.len() - 1);
            }
            let received = read_frame(Observed {
                bytes: &wire,
                reads: 0,
            });
            assert_eq!(received.is_ok(), complete);
            if let Ok(data) = received {
                assert_eq!(decode(&data).unwrap().1, "fixture-cookie");
                assert!(allocation::pending());
                drop(data);
            }
            allocation::observed(true);
        }
    }

    #[test]
    fn private_socket_delivers_one_frame_and_propagates_denial() {
        let (parent, mut child) = UnixStream::pair().unwrap();
        child
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        parent
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let worker = std::thread::spawn(move || {
            let mut header = [0; 4];
            child.read_exact(&mut header).unwrap();
            let len = u32::from_be_bytes(header) as usize;
            assert!(len <= MAX_FRAME);
            let mut buffer = Zeroizing::new(vec![0; len]);
            child.read_exact(&mut buffer).unwrap();
            let (uids, cookie, prompt) = decode(&buffer).unwrap();
            assert_eq!(uids, [1000]);
            assert_eq!(cookie, "dummy\\\"");
            assert_eq!(prompt, "first\nsecond");
            child.write_all(&[0]).unwrap();
        });
        let cookie = Zeroizing::new("dummy\\\"".to_owned());
        assert!(!request(&parent, &[1000], cookie, "first\nsecond").unwrap());
        worker.join().unwrap();
    }

    #[test]
    fn isolated_replies_and_disconnect_leave_the_next_conversation_clean() {
        const CHILD: &str = "KEYVEIL_PHASE8_POLKIT_CHILD";
        const SECRET: &str = "phase8-private-polkit-cookie";
        if std::env::var_os(CHILD).is_some() {
            keyveil_credentials::memory::protect().unwrap();
            for valid in [true, false] {
                let (parent, child) = UnixStream::pair().unwrap();
                drop(child);
                let cookie = Zeroizing::new(if valid {
                    SECRET.to_owned()
                } else {
                    format!("{SECRET}\n")
                });
                allocation::track(cookie.as_bytes());
                let result = request(&parent, &[1000], cookie, "current-question");
                assert_eq!(result.is_err(), valid);
                assert!(!result.unwrap_or(false));
                allocation::observed(true);
            }
            for (index, outcome) in [Some(1), Some(0), None, Some(2), Some(1)]
                .into_iter()
                .enumerate()
            {
                let (parent, mut child) = UnixStream::pair().unwrap();
                parent
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                child
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let receiver = std::thread::spawn(move || {
                    let data = read_frame(&child).unwrap();
                    let (users, cookie, context) = decode(&data).unwrap();
                    assert_eq!(users, [1000]);
                    assert_eq!(cookie, format!("{SECRET}-{index}"));
                    assert_eq!(context, "current-question");
                    // The caller's original cookie is gone before waiting for authorization.
                    allocation::observed(true);
                    allocation::track(&data);
                    drop(data);
                    allocation::observed(true);
                    if let Some(outcome) = outcome {
                        child.write_all(&[outcome]).unwrap();
                    }
                });
                let cookie = Zeroizing::new(format!("{SECRET}-{index}"));
                allocation::track(cookie.as_bytes());
                let result = request(&parent, &[1000], cookie, "current-question");
                assert_eq!(result.is_ok(), outcome.is_some());
                assert_eq!(result.unwrap_or(false), outcome == Some(1));
                receiver.join().unwrap();
            }
            return;
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "worker::tests::isolated_replies_and_disconnect_leave_the_next_conversation_clean",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let started = std::time::Instant::now();
        while child.try_wait().unwrap().is_none() {
            if started.elapsed() > Duration::from_secs(15) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("isolated Polkit socket fixture timed out");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let output = child.wait_with_output().unwrap();
        for log in [&output.stdout, &output.stderr] {
            assert!(
                !log.windows(SECRET.len())
                    .any(|bytes| bytes == SECRET.as_bytes())
            );
        }
        assert!(
            output.status.success(),
            "isolated Polkit socket fixture failed"
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed; 0 failed"));
    }

    #[test]
    fn private_frame_is_bounded_after_escaping() {
        let users = [1000, 1001];
        let cookie = "fixture\\\"";
        let empty = encode(&users, cookie, "").unwrap().len();
        let context = "x".repeat(MAX_FRAME - empty);
        let frame = encode(&users, cookie, &context).unwrap();
        assert_eq!(frame.len(), MAX_FRAME);
        let (uids, raw, prompt) = decode(&frame).unwrap();
        assert_eq!(uids, users);
        assert_eq!(raw, cookie);
        assert_eq!(raw.as_ptr(), frame[2..].as_ptr());
        assert_eq!(prompt, context);
        assert!(encode(&users, cookie, &(context + "x")).is_none());
        assert!(encode(&users, cookie, &"\n".repeat(MAX_FRAME / 2)).is_none());
        assert!(encode(&[0; 257], cookie, "").is_none());
    }

    #[test]
    fn invalid_cookie_or_metadata_never_reaches_a_native_session() {
        for cookie in ["", "a\0b", "a\nb", "a\rb", &"x".repeat(8193)] {
            assert!(encode(&[1], cookie, "input").is_none());
        }
        let max = "x".repeat(8192);
        let mut frame = encode(&[1], &max, "input").unwrap();
        assert_eq!(decode(&frame).unwrap().1, max);
        for n in [0, 1, 2, 8193, 8194, frame.len() - 1] {
            assert!(decode(&frame[..n]).is_none());
        }
        for byte in [0, b'\r', b'\n', 0xff] {
            frame[2] = byte;
            assert!(decode(&frame).is_none());
        }
    }
}
