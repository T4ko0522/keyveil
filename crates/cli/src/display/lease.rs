//! Client contracts also exercised by the real terminal-session fixture.
use crate::request::loss_reason;
use keyveil_daemon::{
    Client, Command, Event as Reply, Kind,
    lease::{CheckId, End, Event, LeaseSession, Operation, Spec},
};
use keyveil_history::Reason;
use std::{
    io::{BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    thread,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(10);

pub(super) fn grant(client: Client, peer: &mut BufReader<UnixStream>, id: &str) -> LeaseSession {
    let spec = Spec::new(
        id.to_owned(),
        Kind::AgentSudo,
        Instant::now() + TIMEOUT,
        Duration::from_millis(50),
        Duration::from_millis(150),
    )
    .unwrap();
    let mut lease = LeaseSession::start(client, spec).unwrap();
    assert!(matches!(receive(peer), Ok(Command::Request { id: owner, .. }) if owner == id));
    send(peer, Reply::Granted { id: id.into() });
    assert_eq!(lease.next_event(TIMEOUT), Some(Event::Granted));
    lease
}

pub(super) fn check(lease: &mut LeaseSession, id: u64) -> Result<bool, Reason> {
    let check = CheckId(id);
    lease
        .submit(Operation::Check(check))
        .map_err(|_| Reason::LeaseLost)?;
    let mut focus = false;
    loop {
        match lease.next_event(TIMEOUT) {
            Some(Event::Focus) => focus = true,
            Some(Event::Checked(reply)) if reply == check => return Ok(focus),
            Some(Event::Lost(loss)) => return Err(loss_reason(loss)),
            event => panic!("unexpected response: {event:?}"),
        }
    }
}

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

fn send(peer: &mut BufReader<UnixStream>, event: Reply) {
    writeln!(peer.get_mut(), "{}", serde_json::to_string(&event).unwrap()).unwrap();
}

#[test]
fn an_idle_focus_cannot_authorize_a_later_revoked_check() {
    let (client, mut peer) = connection();
    let mut lease = grant(client, &mut peer, "active");
    assert!(matches!(receive(&mut peer), Ok(Command::Poll)));
    let daemon = thread::spawn(move || {
        send(
            &mut peer,
            Reply::Focus {
                id: "active".into(),
            },
        );
        assert!(matches!(receive(&mut peer), Ok(Command::Poll)));
        send(
            &mut peer,
            Reply::Revoked {
                id: "active".into(),
            },
        );
    });
    assert_eq!(check(&mut lease, 1), Err(Reason::LeaseLost));
    lease.end(End::Disconnect);
    daemon.join().unwrap();
}

#[test]
fn successful_check_does_not_release_an_unconfirmed_stop() {
    let (client, mut peer) = connection();
    let mut lease = grant(client, &mut peer, "active");
    let daemon = thread::spawn(move || {
        assert!(matches!(receive(&mut peer), Ok(Command::Poll)));
        send(
            &mut peer,
            Reply::Granted {
                id: "active".into(),
            },
        );
        assert_eq!(
            receive(&mut peer).unwrap_err().kind(),
            std::io::ErrorKind::UnexpectedEof
        );
    });
    assert_eq!(check(&mut lease, 1), Ok(false));
    lease.end(End::Disconnect);
    daemon.join().unwrap();
}

#[test]
fn focus_for_another_owner_invalidates_the_grant() {
    let (client, mut peer) = connection();
    let mut lease = grant(client, &mut peer, "active");
    let daemon = thread::spawn(move || {
        assert!(matches!(receive(&mut peer), Ok(Command::Poll)));
        send(&mut peer, Reply::Focus { id: "other".into() });
    });
    assert_eq!(check(&mut lease, 1), Err(Reason::LeaseLost));
    lease.end(End::Disconnect);
    daemon.join().unwrap();
}

#[test]
fn revocation_while_the_owner_is_busy_forbids_a_later_launch() {
    let (client, mut peer) = connection();
    let mut lease = grant(client, &mut peer, "active");
    assert!(matches!(receive(&mut peer), Ok(Command::Poll)));
    send(
        &mut peer,
        Reply::Granted {
            id: "active".into(),
        },
    );
    assert!(matches!(receive(&mut peer), Ok(Command::Poll)));
    send(
        &mut peer,
        Reply::Revoked {
            id: "active".into(),
        },
    );
    assert_eq!(
        lease.next_event(TIMEOUT),
        Some(Event::Lost(keyveil_daemon::lease::Loss::Revoked))
    );
    assert_eq!(check(&mut lease, 1), Err(Reason::LeaseLost));
    lease.end(End::Disconnect);
    assert_eq!(
        receive(&mut peer).unwrap_err().kind(),
        std::io::ErrorKind::UnexpectedEof
    );
}

#[test]
fn an_expired_lease_cannot_authorize_a_launch() {
    let (client, mut peer) = connection();
    let spec = Spec::new(
        "active".into(),
        Kind::AgentSudo,
        Instant::now(),
        TIMEOUT,
        TIMEOUT,
    )
    .unwrap();
    let mut lease = LeaseSession::start(client, spec).unwrap();
    assert_eq!(
        lease.next_event(TIMEOUT),
        Some(Event::Lost(keyveil_daemon::lease::Loss::Deadline))
    );
    assert!(!lease.is_active());
    lease.end(End::Disconnect);
    assert_eq!(
        receive(&mut peer).unwrap_err().kind(),
        std::io::ErrorKind::UnexpectedEof
    );
}

fn after_slow_recheck(id: &str, commit: impl FnOnce()) {
    let (client, mut peer) = connection();
    let mut lease = grant(client, &mut peer, id);
    let granted = Reply::Granted { id: id.into() };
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
        assert_eq!(check(&mut lease, 1), Ok(false));
        commit();
    });
    lease.end(End::Disconnect);
}

#[test]
fn a_fresh_check_can_follow_a_slow_in_flight_poll() {
    after_slow_recheck("active", || {});
}

#[test]
fn slow_recheck_allows_launch_and_hold_with_or_without_cache() {
    for cache in [false, true] {
        for launch in [true, false] {
            let deadline = crate::now_ms() + 10_000;
            let command = crate::session::boundary::with_prepared(cache, deadline, |cli, id, _| {
                after_slow_recheck(id, || {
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
    let (client, mut peer) = connection();
    let mut lease = grant(client, &mut peer, "active");
    assert_eq!(check(&mut lease, 1), Err(Reason::LeaseLost));
    lease.end(End::Disconnect);
}

#[test]
fn losing_the_owner_never_releases_an_unconfirmed_request() {
    let (client, mut peer) = connection();
    let lease = grant(client, &mut peer, "active");
    drop(lease);
    assert_eq!(
        receive(&mut peer).unwrap_err().kind(),
        std::io::ErrorKind::UnexpectedEof
    );
}

#[test]
fn slow_startup_keeps_the_grant_and_delivers_focus_once() {
    let (client, mut peer) = connection();
    let mut lease = grant(client, &mut peer, "active");
    let daemon = thread::spawn(move || {
        let mut focus = true;
        loop {
            match receive(&mut peer) {
                Ok(Command::Poll) => {
                    let id = "active".to_owned();
                    let event = if std::mem::take(&mut focus) {
                        Reply::Focus { id }
                    } else {
                        Reply::Granted { id }
                    };
                    send(&mut peer, event);
                }
                Ok(Command::Release { id }) if id == "active" => {
                    send(&mut peer, Reply::Idle);
                    return true;
                }
                _ => return false,
            }
        }
    });
    thread::sleep(Duration::from_millis(1400));
    let first = check(&mut lease, 1);
    let next = check(&mut lease, 2);
    lease.end(End::Release);
    assert_eq!(first, Ok(true));
    assert_eq!(next, Ok(false));
    assert!(daemon.join().unwrap());
}
