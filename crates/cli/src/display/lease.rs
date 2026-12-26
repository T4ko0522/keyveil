use crate::now_ms;
use keyveil_daemon::{Client, Command, Event};
use keyveil_history::Reason;
use std::{sync::mpsc, thread, time::Duration};

enum Request {
    Check(mpsc::SyncSender<bool>),
    Release,
}

pub(super) struct Lease {
    requests: mpsc::Sender<Request>,
    worker: thread::JoinHandle<()>,
    deadline_ms: u64,
}

impl Lease {
    pub(super) fn start(mut client: Client, id: String, deadline_ms: u64) -> Self {
        // Only this thread reads the granted connection. Session startup can
        // block longer than the normal interval between daemon polls.
        let (requests, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let mut focus = false;
            loop {
                let reply = match rx.recv_timeout(Duration::from_millis(150)) {
                    Ok(Request::Release) => {
                        let _ = client.send(&Command::Release { id });
                        return;
                    }
                    Ok(Request::Check(tx)) => Some(tx),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                };
                if now_ms() >= deadline_ms {
                    return;
                }
                match client.send(&Command::Poll) {
                    Ok(Event::Granted { id: owner }) if owner == id => (),
                    Ok(Event::Focus { id: owner }) if owner == id => focus = true,
                    _ => return,
                }
                if let Some(tx) = reply
                    && tx.send(std::mem::take(&mut focus)).is_err()
                {
                    return;
                }
            }
        });
        Self {
            requests,
            worker,
            deadline_ms,
        }
    }

    // An explicit check always waits for a fresh reply, even after an idle poll.
    pub(super) fn check(&self) -> Result<bool, Reason> {
        let (tx, rx) = mpsc::sync_channel(1);
        let _ = self.requests.send(Request::Check(tx));
        // Client bounds each socket operation. An idle poll may still be in
        // flight, so two valid round trips can exceed one socket timeout.
        let remaining = self.deadline_ms.saturating_sub(now_ms());
        let reply = rx.recv_timeout(Duration::from_millis(remaining));
        if now_ms() >= self.deadline_ms {
            return Err(Reason::Deadline);
        }
        reply.map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => Reason::Deadline,
            mpsc::RecvTimeoutError::Disconnected => Reason::LeaseLost,
        })
    }

    pub(super) fn finish(self, stopped: bool) {
        if stopped {
            let _ = self.requests.send(Request::Release);
        }
        drop(self.requests);
        let _ = self.worker.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufReader, Write},
        os::unix::net::{UnixListener, UnixStream},
        thread,
        time::Duration,
    };

    fn connection() -> (Client, BufReader<UnixStream>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("daemon.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let client = Client::connect(&path).unwrap();
        let (peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        (client, BufReader::new(peer))
    }

    fn receive(peer: &mut BufReader<UnixStream>) -> std::io::Result<Command> {
        let bytes = keyveil_daemon::read_frame(peer)?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    fn send(peer: &mut BufReader<UnixStream>, event: Event) {
        writeln!(peer.get_mut(), "{}", serde_json::to_string(&event).unwrap()).unwrap();
    }

    #[test]
    fn revocation_while_the_owner_is_busy_forbids_a_later_launch() {
        let (client, mut peer) = connection();
        let lease = Lease::start(client, "active".into(), now_ms() + 10_000);
        assert!(matches!(receive(&mut peer), Ok(Command::Poll)));
        send(
            &mut peer,
            Event::Granted {
                id: "active".into(),
            },
        );
        assert!(matches!(receive(&mut peer), Ok(Command::Poll)));
        send(
            &mut peer,
            Event::Revoked {
                id: "active".into(),
            },
        );
        assert_eq!(
            receive(&mut peer).unwrap_err().kind(),
            std::io::ErrorKind::UnexpectedEof
        );
        assert_eq!(lease.check(), Err(Reason::LeaseLost));
        lease.finish(false);
    }

    #[test]
    fn an_expired_lease_cannot_authorize_a_launch() {
        let (client, mut peer) = connection();
        let lease = Lease::start(client, "active".into(), now_ms());
        assert_eq!(lease.check(), Err(Reason::Deadline));
        lease.finish(false);
        assert_eq!(
            receive(&mut peer).unwrap_err().kind(),
            std::io::ErrorKind::UnexpectedEof
        );
    }

    fn after_slow_recheck(id: &str, deadline: u64, commit: impl FnOnce()) {
        let (client, mut peer) = connection();
        let lease = Lease::start(client, id.into(), deadline);
        let granted = Event::Granted { id: id.into() };
        // Start the check while the daemon is still handling the idle poll.
        assert!(matches!(receive(&mut peer), Ok(Command::Poll)));
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(650));
                send(&mut peer, granted.clone());
                assert!(matches!(receive(&mut peer), Ok(Command::Poll)));
                thread::sleep(Duration::from_millis(650));
                send(&mut peer, granted);
            });
            assert_eq!(lease.check(), Ok(false));
            commit();
        });
        lease.finish(false);
    }

    #[test]
    fn a_fresh_check_can_follow_a_slow_in_flight_poll() {
        after_slow_recheck("active", now_ms() + 10_000, || {});
    }

    #[test]
    fn slow_recheck_allows_launch_and_hold_with_or_without_cache() {
        for cache in [false, true] {
            for launch in [true, false] {
                let deadline = now_ms() + 10_000;
                let command =
                    crate::session::boundary::with_prepared(cache, deadline, |cli, id, _| {
                        after_slow_recheck(id, deadline, || {
                            if launch {
                                cli.write_all(b"L").unwrap();
                            } else {
                                crate::session::hold(cli).unwrap();
                            }
                        });
                    })
                    .unwrap();
                assert_eq!(command.is_some(), launch, "cache={cache}");
            }
        }
    }

    #[test]
    fn an_unresponsive_daemon_cannot_confirm_a_lease() {
        let (client, _peer) = connection();
        let lease = Lease::start(client, "active".into(), now_ms() + 10_000);
        assert_eq!(lease.check(), Err(Reason::LeaseLost));
        lease.finish(false);
    }

    #[test]
    fn losing_the_owner_never_releases_an_unconfirmed_request() {
        let (client, mut peer) = connection();
        let lease = Lease::start(client, "active".into(), now_ms() + 10_000);
        drop(lease);
        assert_eq!(
            receive(&mut peer).unwrap_err().kind(),
            std::io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn slow_startup_keeps_the_grant_and_delivers_focus_once() {
        let (client, mut peer) = connection();
        let daemon = thread::spawn(move || {
            let mut focus = true;
            loop {
                match receive(&mut peer) {
                    Ok(Command::Poll) => {
                        let id = "active".to_owned();
                        let event = if std::mem::take(&mut focus) {
                            Event::Focus { id }
                        } else {
                            Event::Granted { id }
                        };
                        send(&mut peer, event);
                    }
                    Ok(Command::Release { id }) if id == "active" => {
                        send(&mut peer, Event::Idle);
                        return true;
                    }
                    _ => return false,
                }
            }
        });
        let lease = Lease::start(client, "active".into(), now_ms() + 10_000);
        thread::sleep(Duration::from_millis(1400));
        let first = lease.check();
        let next = lease.check();
        lease.finish(true);
        assert_eq!(first, Ok(true));
        assert_eq!(next, Ok(false));
        assert!(daemon.join().unwrap());
    }
}
