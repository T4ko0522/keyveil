//! Replay five-byte hints or observe the detector socket. LOCK! and OPEN!
//! are synthetic events and are only valid on standard input.
use keyveil_daemon::touch_hints::Hints;
use std::{
    io::{self, Read},
    os::unix::net::UnixStream,
    time::Instant,
};

#[derive(Default)]
struct Replay {
    hints: Hints,
    locked: bool,
}
impl Replay {
    fn active(&self) -> [bool; 2] {
        let now = Instant::now();
        [
            self.hints.u2f_or_fido2_waiting(now),
            self.hints.hmac_waiting(now),
        ]
    }
    fn consume(&mut self, frame: &[u8; 5]) -> io::Result<()> {
        match frame {
            b"LOCK!" => self.locked = true,
            b"OPEN!" => self.locked = false,
            _ => self.hints.observe(frame, Instant::now())?,
        }
        if self.locked {
            self.hints.suppress(&[]);
        }
        Ok(())
    }
}
fn read_frames(
    mut input: impl Read,
    mut consume: impl FnMut(&[u8; 5]) -> io::Result<()>,
) -> io::Result<()> {
    let mut frame = [0; 5];
    while input.read(&mut frame[..1])? != 0 {
        input.read_exact(&mut frame[1..])?;
        consume(&frame)?;
    }
    Ok(())
}

fn replay(
    state: &mut Replay,
    input: impl Read,
    mut changed: impl FnMut([bool; 2]),
) -> io::Result<()> {
    let mut previous = state.active();
    let result = read_frames(input, |frame| {
        state.consume(frame)?;
        let active = state.active();
        if active != previous {
            changed(active);
            previous = active;
        }
        Ok(())
    });
    state.hints.disconnect();
    if previous != [false; 2] {
        changed([false; 2]);
    }
    result
}

fn observe_socket(socket: UnixStream, mut changed: impl FnMut([bool; 2])) -> io::Result<()> {
    let mut hints = Hints::default();
    let mut previous = [false; 2];
    // Observe wire transitions only. Neither a UI timeout nor EOF is an end frame.
    let time = Instant::now();
    read_frames(socket, |frame| {
        hints.observe(frame, time)?;
        let active = [hints.u2f_or_fido2_waiting(time), hints.hmac_waiting(time)];
        if active != previous {
            changed(active);
            previous = active;
        }
        Ok(())
    })
}

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let result = match (args.next(), args.next()) {
        (None, None) => replay(&mut Replay::default(), io::stdin().lock(), |active| {
            println!("u2f_or_fido2={} hmac={}", active[0], active[1]);
        }),
        (Some(arg), None) if arg == "--socket" => {
            let path =
                keyveil_daemon::runtime_dir()?.with_file_name("yubikey-touch-detector.socket");
            let socket = UnixStream::connect(path)?;
            let started = Instant::now();
            println!("connected");
            observe_socket(socket, |active| {
                println!(
                    "elapsed_ms={} u2f_or_fido2={} hmac={}",
                    started.elapsed().as_millis(),
                    active[0],
                    active[1]
                );
            })
        }
        _ => return Err(io::Error::other("usage: touch_hints [--socket]")),
    };
    println!("disconnected");
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, time::Duration};

    #[test]
    fn socket_reports_each_edge_and_rejects_synthetic_events() {
        let (mut detector, receiver) = UnixStream::pair().unwrap();
        detector
            .write_all(b"GPG_1MAC_1U2F_1MAC_0U2F_0GPG_0LOCK!")
            .unwrap();
        drop(detector);
        let mut changes = vec![];
        let result = observe_socket(receiver, |v| changes.push(v));
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(
            changes,
            [[false, true], [true, true], [true, false], [false, false]]
        );
    }

    #[test]
    fn socket_disconnect_is_not_a_detector_end_frame() {
        for suffix in [&b""[..], b"MAC_"] {
            let (mut detector, receiver) = UnixStream::pair().unwrap();
            detector.write_all(b"MAC_1").unwrap();
            detector.write_all(suffix).unwrap();
            drop(detector);
            let mut changes = vec![];
            let result = observe_socket(receiver, |v| changes.push(v));
            assert_eq!(
                result.err().map(|error| error.kind()),
                (!suffix.is_empty()).then_some(io::ErrorKind::UnexpectedEof)
            );
            assert_eq!(changes, [[false, true]]);
        }
    }

    #[test]
    fn partial_starts_during_lock_only_suppress_the_matching_source() {
        for (frame, blocked) in [(b"U2F_1", [false, true]), (b"MAC_1", [true, false])] {
            for split in 1..frame.len() {
                let mut hints = Hints::default();
                let now = Instant::now();
                hints.suppress(&frame[..split]);
                hints.observe(b"U2F_1", now).unwrap();
                hints.observe(b"MAC_1", now).unwrap();
                assert_eq!(
                    [hints.u2f_or_fido2_waiting(now), hints.hmac_waiting(now)],
                    blocked
                );
            }
        }
    }

    #[test]
    fn duplicate_starts_do_not_extend_either_deadline() {
        let mut hints = Hints::default();
        let start = Instant::now();
        let later = start + Duration::from_secs(30);
        let expired = start + Duration::from_secs(120);
        hints.observe(b"MAC_1", start).unwrap();
        hints.observe(b"MAC_1", later).unwrap();
        hints.observe(b"U2F_1", later).unwrap();
        hints.observe(b"U2F_1", expired).unwrap();
        assert!(!hints.hmac_waiting(expired));
        assert!(hints.u2f_or_fido2_waiting(expired));
        assert!(!hints.u2f_or_fido2_waiting(later + Duration::from_secs(120)));
    }

    #[test]
    fn malformed_detector_frame_stops_replay_and_clears_both_waits() {
        let mut changes = Vec::new();
        let mut state = Replay::default();
        let result = replay(&mut state, &b"U2F_1MAC_1BAD_1U2F_0MAC_0"[..], |v| {
            changes.push(v)
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(changes, [[true, false], [true, true], [false, false]]);
    }

    #[test]
    fn every_disconnect_clears_visible_waits_and_quarantines_reconnected_starts() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::ConnectionReset.into())
            }
        }
        let inputs: Vec<(Box<dyn Read>, Option<io::ErrorKind>)> = vec![
            (Box::new(io::Cursor::new(b"")), None),
            (
                Box::new(io::Cursor::new(b"U2")),
                Some(io::ErrorKind::UnexpectedEof),
            ),
            (Box::new(Broken), Some(io::ErrorKind::ConnectionReset)),
            (
                Box::new(io::Cursor::new(b"MA").chain(Broken)),
                Some(io::ErrorKind::ConnectionReset),
            ),
        ];
        for (input, error) in inputs {
            let mut state = Replay::default();
            state.consume(b"U2F_1").unwrap();
            let mut transitions = vec![];
            let result = replay(&mut state, input, |v| transitions.push(v));
            assert_eq!(result.err().map(|e| e.kind()), error);
            assert_eq!(transitions, vec![[false; 2]]);
            for frame in [b"U2F_1", b"MAC_1"] {
                state.consume(frame).unwrap();
            }
            assert_eq!(state.active(), [false; 2]);
            for frame in [b"MAC_0", b"MAC_1"] {
                state.consume(frame).unwrap();
            }
            assert_eq!(state.active(), [false, true]);
        }
    }

    #[test]
    fn starts_during_lock_stay_suppressed_until_their_own_end() {
        let mut state = Replay::default();
        for frame in [
            b"LOCK!", b"U2F_1", b"MAC_1", b"OPEN!", b"GPG_0", b"U2F_1", b"MAC_1",
        ] {
            state.consume(frame).unwrap();
        }
        assert_eq!(state.active(), [false; 2]);
        for frame in [b"U2F_0", b"GPG_1", b"U2F_1"] {
            state.consume(frame).unwrap();
        }
        assert_eq!(state.active(), [true, false]);
        state.consume(b"MAC_0").unwrap();
        assert_eq!(state.active(), [true, false]);
    }

    #[test]
    fn mixed_frames_emit_independent_transitions_and_clear_on_eof() {
        let mut state = Replay::default();
        let mut changes = vec![];
        replay(
            &mut state,
            &b"GPG_1U2F_1MAC_1U2F_1GPG_0U2F_0MAC_0MAC_1"[..],
            |v| changes.push(v),
        )
        .unwrap();
        assert_eq!(
            changes,
            vec![
                [true, false],
                [true, true],
                [false, true],
                [false, false],
                [false, true],
                [false, false]
            ]
        );
    }

    #[test]
    fn independent_waits_end_in_either_order() {
        for first in [0, 1] {
            let mut state = Replay::default();
            for frame in [b"U2F_1", b"MAC_1", b"MAC_1"] {
                state.consume(frame).unwrap();
            }
            assert_eq!(state.active(), [true, true]);
            let ends = [b"U2F_0", b"MAC_0"];
            state.consume(ends[first]).unwrap();
            assert_eq!(state.active(), [first == 1, first == 0]);
            state.consume(ends[1 - first]).unwrap();
            assert_eq!(state.active(), [false; 2]);
        }
    }

    #[test]
    fn lock_or_disconnect_forgets_waits_and_suppresses_stale_starts() {
        let mut state = Replay::default();
        state.consume(b"MAC_1").unwrap();
        state.consume(b"U2F_1").unwrap();
        state.consume(b"LOCK!").unwrap();
        state.consume(b"OPEN!").unwrap();
        for frame in [b"U2F_1", b"MAC_1", b"GPG_1"] {
            state.consume(frame).unwrap();
        }
        assert_eq!(state.active(), [false; 2]);
        state.consume(b"MAC_0").unwrap();
        state.consume(b"MAC_1").unwrap();
        assert_eq!(state.active(), [false, true]);
    }
}
