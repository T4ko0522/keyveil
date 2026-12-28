//! Client contracts over the same newline-framed sockets as keyveild.
use keyveil_daemon::{
    Client, Command, Event as Reply, Kind,
    lease::{CheckId, End, EndResult, Event, LeaseSession, Loss, Operation, Spec, SubmitError},
    new_request_id, read_frame,
};
use std::{
    io::{self, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(50);

struct Peer(BufReader<UnixStream>);

impl Peer {
    fn read(&mut self) -> Command {
        serde_json::from_slice(&read_frame(&mut self.0).unwrap()).unwrap()
    }

    fn send(&mut self, reply: Reply) {
        writeln!(
            self.0.get_mut(),
            "{}",
            serde_json::to_string(&reply).unwrap()
        )
        .unwrap();
    }

    fn grant(&mut self) {
        self.send(Reply::Granted { id: "owner".into() });
    }

    fn eof(&mut self) {
        assert_eq!(
            read_frame(&mut self.0).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
}

fn start(kind: Kind, timeout: Duration) -> (LeaseSession, Peer) {
    start_with_poll(kind, timeout, WAIT * 2)
}

fn start_with_poll(kind: Kind, timeout: Duration, active_poll: Duration) -> (LeaseSession, Peer) {
    let path = std::env::temp_dir().join(new_request_id().unwrap());
    let listener = UnixListener::bind(&path).unwrap();
    let client = Client::connect(&path).unwrap();
    let (peer, _) = listener.accept().unwrap();
    std::fs::remove_file(path).unwrap();
    peer.set_read_timeout(Some(WAIT)).unwrap();
    let spec = Spec::new(
        "owner".into(),
        kind,
        Instant::now() + timeout,
        POLL,
        active_poll,
    )
    .unwrap();
    let deadline = spec.deadline_ms();
    let session = LeaseSession::start(client, spec).unwrap();
    let mut peer = Peer(BufReader::new(peer));
    assert!(matches!(
        peer.read(), Command::Request { id, kind: actual, deadline_ms }
        if id == "owner" && kind == actual && deadline_ms == deadline
    ));
    (session, peer)
}

#[test]
fn a_busy_check_waits_for_a_new_round_trip_and_delivers_focus_once() {
    let (mut session, mut peer) = start_with_poll(Kind::AgentSudo, WAIT, POLL);
    peer.send(Reply::Queued);
    assert_eq!(session.next_event(WAIT), Some(Event::Queued));
    assert!(!session.is_active());
    session.poll_queued().unwrap();
    assert_eq!(session.poll_queued(), Err(SubmitError::Inactive));
    assert!(matches!(peer.read(), Command::Poll));
    peer.grant();
    assert_eq!(session.next_event(WAIT), Some(Event::Granted));
    assert!(session.is_active());
    assert!(matches!(peer.read(), Command::Poll));
    let id = CheckId(7);
    session.submit(Operation::Check(id)).unwrap();
    assert_eq!(
        session.submit(Operation::Check(CheckId(8))),
        Err(SubmitError::Busy)
    );
    peer.grant();
    assert!(matches!(peer.read(), Command::Poll));
    assert_eq!(session.next_event(Duration::ZERO), None);
    peer.send(Reply::Focus { id: "owner".into() });
    assert_eq!(session.next_event(WAIT), Some(Event::Focus));
    assert_eq!(session.next_event(WAIT), Some(Event::Checked(id)));
    assert_eq!(session.next_event(Duration::ZERO), None);
    assert_eq!(session.end(End::Disconnect), EndResult::Disconnected);
    peer.eof();
}

#[test]
fn a_transfer_requires_a_matching_grant_and_cannot_be_replayed() {
    for reply in [
        Reply::Granted { id: "owner".into() },
        Reply::Focus { id: "owner".into() },
        Reply::Granted {
            id: "different".into(),
        },
        Reply::Rejected,
    ] {
        let (mut session, mut peer) = start(Kind::Interaction, WAIT);
        peer.grant();
        assert_eq!(session.next_event(WAIT), Some(Event::Granted));
        session
            .submit(Operation::ContinueNotification(CheckId(1)))
            .unwrap();
        assert!(matches!(peer.read(), Command::ContinueNotification { id } if id == "owner"));
        peer.send(reply.clone());
        match reply {
            Reply::Granted { ref id } if id == "owner" => {
                assert_eq!(session.next_event(WAIT), Some(Event::Continued(CheckId(1))));
                assert_eq!(
                    session.submit(Operation::ContinueNotification(CheckId(2))),
                    Err(SubmitError::NotInteraction)
                );
                session.submit(Operation::Check(CheckId(3))).unwrap();
                assert!(matches!(peer.read(), Command::Poll));
                peer.grant();
                assert_eq!(session.next_event(WAIT), Some(Event::Checked(CheckId(3))));
                assert_eq!(session.end(End::FinishInteraction), EndResult::Rejected);
            }
            _ => {
                let why = if reply == Reply::Rejected {
                    Loss::Rejected
                } else {
                    Loss::Protocol
                };
                assert_eq!(session.next_event(WAIT), Some(Event::Lost(why)));
                assert!(!session.is_active());
                assert_eq!(
                    session.submit(Operation::Check(CheckId(2))),
                    Err(SubmitError::Inactive)
                );
                session.end(End::Disconnect);
            }
        }
        peer.eof();
    }
}

#[test]
fn finishing_a_dialog_needs_an_explicit_idle_and_never_retries() {
    for (reply, expected) in [
        (Some(Reply::Idle), EndResult::InteractionAccepted),
        (Some(Reply::Rejected), EndResult::Rejected),
        (None, EndResult::Unconfirmed),
    ] {
        let (mut session, mut peer) = start(Kind::Interaction, WAIT);
        peer.grant();
        assert_eq!(session.next_event(WAIT), Some(Event::Granted));
        let server = std::thread::spawn(move || {
            assert!(matches!(peer.read(), Command::FinishInteraction { id } if id == "owner"));
            if let Some(reply) = reply {
                peer.send(reply);
                peer.eof();
            }
        });
        assert_eq!(session.end(End::FinishInteraction), expected);
        server.join().unwrap();
    }
}

#[test]
fn a_queued_request_is_never_an_owner_after_idle_or_cancellation() {
    for cancel in [true, false] {
        let (mut session, mut peer) = start(Kind::SshSudo, WAIT);
        peer.send(Reply::Queued);
        assert_eq!(session.next_event(WAIT), Some(Event::Queued));
        if !cancel {
            session.poll_queued().unwrap();
            assert!(matches!(peer.read(), Command::Poll));
            peer.send(Reply::Idle);
            assert_eq!(
                session.next_event(WAIT),
                Some(Event::Lost(Loss::QueueEnded))
            );
        }
        assert_eq!(session.end(End::Disconnect), EndResult::Disconnected);
        peer.eof();
    }
}

#[test]
fn no_queue_poll_is_sent_while_the_owner_is_checking_for_cancellation() {
    let (mut session, mut peer) = start(Kind::Interaction, WAIT);
    peer.send(Reply::Queued);
    assert_eq!(session.next_event(WAIT), Some(Event::Queued));
    // Withhold consent for longer than the poll interval. The next wire
    // action must be EOF, including when the owner was busy checking a pipe.
    std::thread::sleep(POLL * 2);
    assert_eq!(session.end(End::Disconnect), EndResult::Disconnected);
    peer.eof();
}

#[test]
fn an_expired_owner_invalidates_actions_but_keeps_a_healthy_connection_until_ui_exit() {
    let (mut session, mut peer) = start(Kind::AgentSudo, Duration::from_millis(350));
    peer.grant();
    assert_eq!(session.next_event(WAIT), Some(Event::Granted));
    assert_eq!(session.next_event(WAIT), Some(Event::Lost(Loss::Deadline)));
    assert!(!session.is_active());
    assert_eq!(
        session.submit(Operation::Check(CheckId(1))),
        Err(SubmitError::Inactive)
    );
    let server = std::thread::spawn(move || {
        assert!(matches!(peer.read(), Command::Release { id } if id == "owner"));
        peer.send(Reply::Idle);
        peer.eof();
    });
    assert_eq!(session.end(End::Release), EndResult::Released);
    server.join().unwrap();
}

#[test]
fn an_unanswered_check_expires_without_a_late_grant_or_reusing_the_socket() {
    let (mut session, mut peer) = start(Kind::AgentSudo, Duration::from_millis(350));
    peer.grant();
    assert_eq!(session.next_event(WAIT), Some(Event::Granted));
    session.submit(Operation::Check(CheckId(4))).unwrap();
    assert!(matches!(peer.read(), Command::Poll));
    assert_eq!(session.next_event(WAIT), Some(Event::Lost(Loss::Deadline)));
    assert!(!session.is_active());
    assert_eq!(session.end(End::Release), EndResult::Disconnected);
    peer.eof();
}

#[test]
fn a_fragmented_reply_cannot_restart_the_lease_timeout() {
    let (mut session, mut peer) = start(Kind::Interaction, Duration::from_millis(450));
    peer.grant();
    assert_eq!(session.next_event(WAIT), Some(Event::Granted));
    session.submit(Operation::Check(CheckId(1))).unwrap();
    assert!(matches!(peer.read(), Command::Poll));
    std::thread::scope(|scope| {
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        scope.spawn(move || {
            // Every individual read succeeds before its timeout, but this is
            // never a complete response. A deadline applies to the whole frame.
            while peer.0.get_mut().write_all(b" ").is_ok()
                && matches!(
                    stopped.recv_timeout(POLL),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                )
            {}
        });
        let result = session.next_event(Duration::from_millis(1500));
        drop(stop);
        assert_eq!(result, Some(Event::Lost(Loss::Deadline)));
        assert_eq!(session.end(End::Release), EndResult::Disconnected);
    });
}

#[test]
fn committed_launch_requires_its_own_round_trip_on_the_display_connection() {
    use keyveil_daemon::Launch;
    let path = std::env::temp_dir().join(new_request_id().unwrap());
    let listener = UnixListener::bind(&path).unwrap();
    let client = Client::connect(&path).unwrap();
    let (peer, _) = listener.accept().unwrap();
    std::fs::remove_file(path).unwrap();
    peer.set_read_timeout(Some(WAIT)).unwrap();
    let spec = Spec::new(
        "owner".into(),
        Kind::AgentSudo,
        Instant::now() + WAIT,
        POLL,
        WAIT,
    )
    .unwrap();
    let launch = Launch {
        id: "owner".into(),
        digest: [1; 32],
        deadline_ms: spec.deadline_ms(),
        cache: false,
        generation: 4,
        presenter: 10,
        terminal: 11,
        sid: 9,
    };
    let mut session = LeaseSession::start(client, spec).unwrap();
    let mut peer = Peer(BufReader::new(peer));
    assert!(matches!(peer.read(), Command::Request { .. }));
    peer.grant();
    assert_eq!(session.next_event(WAIT), Some(Event::Granted));
    let approver = session.approver();
    std::thread::scope(|scope| {
        let task = scope.spawn(|| approver.approve(launch.clone()));
        assert!(matches!(peer.read(), Command::ApproveSudo(actual) if actual == launch));
        peer.send(Reply::Rejected);
        assert!(!task.join().unwrap());
    });
    assert_eq!(session.next_event(WAIT), Some(Event::Lost(Loss::Rejected)));
    assert_eq!(session.end(End::Disconnect), EndResult::Disconnected);
}
