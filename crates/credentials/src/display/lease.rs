use keyveil_daemon::{
    Client, Kind,
    lease::{CheckId, End, EndResult, Event, LeaseSession, Operation, Spec},
};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::{
    os::fd::AsFd,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const POLL: Duration = Duration::from_millis(35);
// The caller observes the response pipe every 15 ms. Check its withdrawal
// between daemon heartbeats so cancellation can finish before the next Poll.
const SOURCE_CHECK: Duration = Duration::from_millis(10);
const VALIDATION_TIMEOUT: Duration = Duration::from_secs(1);
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct Validation {
    transfer: bool,
    expires: Instant,
    completed: mpsc::Sender<()>,
}

#[derive(Default)]
pub(super) struct LeaseSignals {
    pub revoked: AtomicBool,
    focus: AtomicBool,
    validating: std::sync::Mutex<()>,
    transfer: std::sync::Mutex<Option<Validation>>,
}
impl LeaseSignals {
    pub fn continue_notification(&self) -> bool {
        self.validate(true)
    }
    pub fn validate(&self, transfer: bool) -> bool {
        self.validate_until(transfer, Instant::now() + VALIDATION_TIMEOUT)
    }
    fn validate_until(&self, transfer: bool, expires: Instant) -> bool {
        let _validation = match self.validating.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::WouldBlock) => return false,
            Err(std::sync::TryLockError::Poisoned(_)) => {
                self.revoked.store(true, Ordering::Release);
                return false;
            }
        };
        if self.revoked.load(Ordering::Acquire) {
            return false;
        }
        let (tx, rx) = mpsc::channel();
        let Ok(mut pending) = self.transfer.lock() else {
            self.revoked.store(true, Ordering::Release);
            return false;
        };
        *pending = Some(Validation {
            transfer,
            expires,
            completed: tx,
        });
        drop(pending);
        if rx
            .recv_timeout(expires.saturating_duration_since(Instant::now()))
            .is_err()
        {
            self.revoked.store(true, Ordering::Release);
            return false;
        }
        !self.revoked.load(Ordering::Acquire)
    }
    pub fn take_focus(&self) -> bool {
        self.focus.swap(false, Ordering::AcqRel)
    }
}

pub(super) fn interact<T>(
    path: &Path,
    timeout: Duration,
    response: impl AsFd + Send,
    render: impl FnOnce(Arc<LeaseSignals>) -> Option<T>,
) -> Option<T> {
    with_lease(
        path,
        Kind::Interaction,
        timeout,
        Some(move || fd_disconnected(&response)),
        render,
    )
}

pub(super) fn agent<T>(
    path: &Path,
    cancelled: impl Fn() -> bool + Send,
    render: impl FnOnce(Arc<LeaseSignals>) -> Option<T>,
) -> Option<T> {
    with_lease(
        path,
        Kind::Interaction,
        Duration::from_secs(120),
        Some(cancelled),
        render,
    )
}

pub(super) fn fd_disconnected(fd: &impl AsFd) -> bool {
    // Only observe errors and hangups. Never write a probe to the response.
    let mut fds = [PollFd::new(fd, PollFlags::empty())];
    !matches!(poll(&mut fds, Some(&Timespec::default())), Ok(0))
}

pub(super) fn notify(path: &Path, render: impl FnOnce(Arc<LeaseSignals>)) {
    with_lease(
        path,
        Kind::Notification,
        Duration::from_secs(5),
        None::<fn() -> bool>,
        |signals| {
            render(signals);
            None::<()>
        },
    );
}

pub(super) fn notice(
    path: &Path,
    touch: bool,
    cancelled: impl Fn() -> bool + Send,
    render: impl FnOnce(Arc<LeaseSignals>),
) {
    with_lease(
        path,
        if touch {
            Kind::Touch
        } else {
            Kind::Notification
        },
        Duration::from_secs(120),
        Some(cancelled),
        |signals| {
            render(signals);
            None::<()>
        },
    );
}

fn with_lease<T>(
    path: &Path,
    kind: Kind,
    timeout: Duration,
    mut response: Option<impl Fn() -> bool + Send>,
    render: impl FnOnce(Arc<LeaseSignals>) -> Option<T>,
) -> Option<T> {
    fn disconnected(response: &Option<impl Fn() -> bool>) -> bool {
        response.as_ref().is_some_and(|check| check())
    }
    if disconnected(&response) {
        return None;
    }
    let deadline = Instant::now().checked_add(timeout)?;
    let deadline_ms = u64::try_from(
        SystemTime::now()
            .checked_add(timeout)?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis(),
    )
    .ok()?;
    let id = format!(
        "{}-{}-{}",
        std::process::id(),
        deadline_ms,
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    let spec = Spec::new(id, kind, deadline, POLL, POLL).ok()?;
    let client = if path == Path::new(keyveil_daemon::CREDENTIAL_LEASE) {
        Client::credential_lease()
    } else {
        Client::connect(path)
    }
    .ok()?;
    if Instant::now() >= deadline || disconnected(&response) {
        return None;
    }
    let mut session = LeaseSession::start(client, spec).ok()?;
    let revoked = Arc::new(LeaseSignals::default());
    loop {
        if Instant::now() >= deadline || disconnected(&response) {
            session.end(End::Disconnect);
            return None;
        }
        match session.next_event(POLL) {
            Some(Event::Granted) => {
                if session.is_active() && Instant::now() < deadline && !disconnected(&response) {
                    break;
                }
                session.end(End::Disconnect);
                return None;
            }
            Some(Event::Queued) => {
                if disconnected(&response) || session.poll_queued().is_err() {
                    session.end(End::Disconnect);
                    return None;
                }
            }
            None => (),
            _ => {
                session.end(End::Disconnect);
                return None;
            }
        }
    }

    // Keep the same connection alive even while Rune starts up and tears down.
    let answer = thread::scope(|scope| {
        let (stop, stopped) = mpsc::channel::<()>();
        let flag = revoked.clone();
        let session = &mut session;
        let response = &mut response;
        scope.spawn(move || {
            let mut pending = None;
            let mut check = 0;
            while matches!(stopped.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                if flag.revoked.load(Ordering::Acquire)
                    || Instant::now() >= deadline
                    || disconnected(response)
                    || !session.is_active()
                {
                    flag.revoked.store(true, Ordering::Release);
                    break;
                }
                if pending.is_none() {
                    let transfer = match flag.transfer.lock() {
                        Ok(mut pending) => pending.take(),
                        Err(_) => {
                            flag.revoked.store(true, Ordering::Release);
                            break;
                        }
                    };
                    if let Some(validation) = transfer {
                        if Instant::now() >= validation.expires {
                            flag.revoked.store(true, Ordering::Release);
                            break;
                        }
                        check += 1;
                        let id = CheckId(check);
                        let operation = if validation.transfer {
                            Operation::ContinueNotification(id)
                        } else {
                            Operation::Check(id)
                        };
                        if session.submit(operation).is_err() {
                            flag.revoked.store(true, Ordering::Release);
                            break;
                        }
                        pending = Some((id, validation));
                    }
                }
                match session.next_event(SOURCE_CHECK) {
                    Some(Event::Focus) => flag.focus.store(true, Ordering::Release),
                    Some(event @ (Event::Checked(_) | Event::Continued(_))) => {
                        let (received, continued) = match event {
                            Event::Checked(id) => (id, false),
                            Event::Continued(id) => (id, true),
                            _ => unreachable!(),
                        };
                        let Some((expected, validation)) = pending.take() else {
                            flag.revoked.store(true, Ordering::Release);
                            break;
                        };
                        if received != expected
                            || continued != validation.transfer
                            || flag.revoked.load(Ordering::Acquire)
                            || Instant::now() >= validation.expires
                            || Instant::now() >= deadline
                            || disconnected(response)
                            || !session.is_active()
                        {
                            flag.revoked.store(true, Ordering::Release);
                            break;
                        }
                        // OpenSSH waits for EOF before the completion notification.
                        if validation.transfer {
                            drop(response.take());
                        }
                        let _ = validation.completed.send(());
                    }
                    None => (),
                    _ => {
                        flag.revoked.store(true, Ordering::Release);
                        break;
                    }
                }
            }
        });
        let result = render(revoked.clone());
        drop(stop);
        result
    });
    if answer.is_none()
        || revoked.revoked.load(Ordering::Acquire)
        || Instant::now() >= deadline
        || disconnected(&response)
        || !session.is_active()
    {
        drop(answer);
        session.end(End::Release);
        return None;
    }
    match session.end(End::FinishInteraction) {
        EndResult::InteractionAccepted if Instant::now() < deadline && !disconnected(&response) => {
            answer
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyveil_daemon::{Command, Event};
    use std::{
        io::{BufReader, Read, Write},
        os::unix::net::UnixListener,
    };
    #[test]
    fn disconnected_source_never_starts_a_daemon_request() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("daemon.sock");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let result = interact(&path, Duration::from_millis(100), writer, |_| {
            panic!("disconnected authentication source must not open a dialog")
        });
        assert_eq!(result, None::<()>);
        assert!(matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
    }

    #[test]
    fn concurrent_confirmation_is_rejected_without_replacing_the_first() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("daemon.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let (poll_started, observed_poll) = mpsc::channel();
        let (resume, resumed) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut incoming = BufReader::new(socket.try_clone().unwrap());
            let mut owner = None;
            let mut poll_started = Some(poll_started);
            loop {
                let command: Command =
                    serde_json::from_slice(&keyveil_daemon::read_frame(&mut incoming).unwrap())
                        .unwrap();
                let ending = matches!(command, Command::Release { .. });
                let event = match command {
                    Command::Request { id, .. } => {
                        owner = Some(id.clone());
                        Event::Granted { id }
                    }
                    Command::Poll => {
                        if let Some(started) = poll_started.take() {
                            started.send(()).unwrap();
                            resumed.recv_timeout(Duration::from_secs(3)).unwrap();
                        }
                        Event::Granted {
                            id: owner.clone().unwrap(),
                        }
                    }
                    Command::ContinueNotification { id } => Event::Granted { id },
                    Command::Release { id } => {
                        assert_eq!(Some(id), owner);
                        Event::Idle
                    }
                    _ => panic!("unexpected lease command"),
                };
                serde_json::to_writer(&mut socket, &event).unwrap();
                socket.write_all(b"\n").unwrap();
                if ending {
                    break;
                }
            }
        });
        let mut confirmations = None;
        agent(
            &path,
            || false,
            |signals| {
                thread::scope(|scope| {
                    let first_signals = signals.clone();
                    let first = scope.spawn(move || first_signals.validate(false));
                    observed_poll.recv_timeout(Duration::from_secs(3)).unwrap();
                    let second = signals.continue_notification();
                    resume.send(()).unwrap();
                    confirmations = Some((first.join().unwrap(), second));
                });
                None::<()>
            },
        );
        server.join().unwrap();
        assert_eq!(confirmations, Some((true, false)));
    }

    #[test]
    fn timed_out_transfer_never_releases_the_response_fd_on_a_late_grant() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("daemon.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let (reader, writer) = std::io::pipe().unwrap();
        let (resume, resumed) = mpsc::channel();
        let (replied, observed_reply) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut incoming = BufReader::new(socket.try_clone().unwrap());
            let mut owner = None;
            loop {
                let command: Command =
                    serde_json::from_slice(&keyveil_daemon::read_frame(&mut incoming).unwrap())
                        .unwrap();
                let ending = matches!(command, Command::Release { .. });
                let transferred = matches!(command, Command::ContinueNotification { .. });
                let event = match command {
                    Command::Request { id, .. } => {
                        owner = Some(id.clone());
                        Event::Granted { id }
                    }
                    Command::Poll => Event::Granted {
                        id: owner.clone().unwrap(),
                    },
                    Command::ContinueNotification { id } => {
                        resumed.recv_timeout(Duration::from_secs(3)).unwrap();
                        Event::Granted { id }
                    }
                    Command::Release { id } => {
                        assert_eq!(Some(id), owner);
                        Event::Idle
                    }
                    _ => panic!("unexpected lease command"),
                };
                serde_json::to_writer(&mut socket, &event).unwrap();
                socket.write_all(b"\n").unwrap();
                if transferred {
                    replied.send(()).unwrap();
                }
                if ending {
                    break;
                }
            }
        });
        let mut outcome = None;
        interact(&path, Duration::from_secs(3), writer, |signals| {
            // Expire the local validation first, while the one-second socket
            // exchange still has time to receive the deliberately late grant.
            let accepted =
                signals.validate_until(true, Instant::now() + Duration::from_millis(400));
            let revoked_after_timeout = signals.revoked.load(Ordering::Acquire);
            resume.send(()).unwrap();
            observed_reply.recv_timeout(Duration::from_secs(3)).unwrap();
            let rechecked = signals.validate(false);
            let mut fds = [PollFd::new(&reader, PollFlags::IN)];
            let hangup = poll(&mut fds, Some(&Timespec::default())).unwrap();
            outcome = Some((accepted, revoked_after_timeout, rechecked, hangup));
            None::<()>
        });
        server.join().unwrap();
        assert_eq!(outcome, Some((false, true, false, 0)));
    }

    #[test]
    fn reader_disconnect_while_queued_never_opens_the_dialog() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("daemon.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let (reader, writer) = std::io::pipe().unwrap();
        let worker = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut incoming = BufReader::new(socket.try_clone().unwrap());
            let request: Command =
                serde_json::from_slice(&keyveil_daemon::read_frame(&mut incoming).unwrap())
                    .unwrap();
            assert!(matches!(
                request,
                Command::Request {
                    kind: Kind::Interaction,
                    ..
                }
            ));
            drop(reader);
            serde_json::to_writer(&mut socket, &Event::Queued).unwrap();
            socket.write_all(b"\n").unwrap();
            assert_eq!(
                keyveil_daemon::read_frame(&mut incoming)
                    .unwrap_err()
                    .kind(),
                std::io::ErrorKind::UnexpectedEof
            );
        });
        let result = interact(&path, Duration::from_secs(3), writer, |_| {
            panic!("disconnected authentication source must not open a dialog")
        });
        assert_eq!(result, None::<()>);
        worker.join().unwrap();
    }

    #[test]
    fn notification_transfer_releases_response_fd_and_keeps_checks_until_release() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("daemon.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let (reader, writer) = std::io::pipe().unwrap();
        let worker = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut incoming = BufReader::new(socket.try_clone().unwrap());
            let mut owner = None;
            let mut transferred = false;
            let mut checked_after_transfer = false;
            loop {
                let command: Command =
                    serde_json::from_slice(&keyveil_daemon::read_frame(&mut incoming).unwrap())
                        .unwrap();
                let ending = matches!(command, Command::Release { .. });
                let event = match command {
                    Command::Request {
                        id,
                        kind: Kind::Interaction,
                        ..
                    } => {
                        assert!(owner.is_none());
                        owner = Some(id.clone());
                        Event::Granted { id }
                    }
                    Command::Poll => {
                        checked_after_transfer |= transferred;
                        Event::Granted {
                            id: owner.clone().unwrap(),
                        }
                    }
                    Command::ContinueNotification { id } => {
                        assert_eq!(Some(&id), owner.as_ref());
                        assert!(!transferred);
                        transferred = true;
                        Event::Granted { id }
                    }
                    Command::Release { id } => {
                        assert_eq!(Some(id), owner);
                        assert!(transferred && checked_after_transfer);
                        Event::Idle
                    }
                    _ => panic!("unexpected notification lease command"),
                };
                serde_json::to_writer(&mut socket, &event).unwrap();
                socket.write_all(b"\n").unwrap();
                if ending {
                    break;
                }
            }
        });
        let result = interact(&path, Duration::from_secs(3), writer, |signals| {
            assert!(signals.continue_notification());
            let mut fds = [PollFd::new(&reader, PollFlags::IN)];
            assert_eq!(poll(&mut fds, Some(&Timespec::default())).unwrap(), 1);
            assert_eq!((&reader).read(&mut [0]).unwrap(), 0);
            drop(reader);
            assert!(signals.validate(false));
            assert!(!signals.revoked.load(Ordering::Acquire));
            None::<()>
        });
        assert!(result.is_none());
        worker.join().unwrap();
    }

    #[test]
    fn poisoned_transfer_revokes_the_display_lease() {
        let signals = LeaseSignals::default();
        let _ = std::panic::catch_unwind(|| {
            let _guard = signals.transfer.lock().unwrap();
            panic!("interrupted transfer");
        });
        assert!(!signals.continue_notification());
        assert!(signals.revoked.load(Ordering::Acquire));
    }
    #[test]
    fn lost_reader_or_revoked_lease_discards_an_already_owned_answer() {
        use rune_edit::SecretString;
        const DUMMY: &str = "dummy-response-only";
        #[derive(Clone, Copy, PartialEq)]
        enum Loss {
            DuringTransfer,
            DuringFinish,
            Locked,
            DaemonGone,
        }
        for loss in [
            Loss::DuringTransfer,
            Loss::DuringFinish,
            Loss::Locked,
            Loss::DaemonGone,
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("daemon.sock");
            let listener = UnixListener::bind(&path).unwrap();
            let (reader, writer) = std::io::pipe().unwrap();
            let worker = thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut incoming = BufReader::new(socket.try_clone().unwrap());
                let mut next = || {
                    let wire = keyveil_daemon::read_frame(&mut incoming).unwrap();
                    assert!(!wire.windows(DUMMY.len()).any(|s| s == DUMMY.as_bytes()));
                    serde_json::from_slice::<Command>(&wire).unwrap()
                };
                let Command::Request { id, .. } = next() else {
                    panic!("request expected")
                };
                let mut reply = |event: Event| {
                    serde_json::to_writer(&mut socket, &event).unwrap();
                    socket.write_all(b"\n").unwrap();
                };
                reply(Event::Granted { id: id.clone() });
                loop {
                    match next() {
                        Command::Poll => reply(Event::Granted { id: id.clone() }),
                        Command::ContinueNotification { id: owner } if owner == id => break,
                        Command::FinishInteraction { id: owner }
                            if owner == id && loss == Loss::DuringFinish =>
                        {
                            drop(reader);
                            reply(Event::Idle);
                            return;
                        }
                        _ => panic!("unexpected lease command"),
                    }
                }
                match loss {
                    Loss::DaemonGone => return,
                    Loss::Locked => reply(Event::Revoked { id: id.clone() }),
                    Loss::DuringTransfer => {
                        drop(reader);
                        reply(Event::Granted { id: id.clone() });
                    }
                    Loss::DuringFinish => unreachable!(),
                }
                assert!(matches!(next(), Command::Release { id: owner } if owner == id));
                reply(Event::Idle);
            });
            let mut retained = std::sync::Weak::new();
            let result = interact(&path, Duration::from_secs(3), writer, |lease| {
                let secret = Arc::new(SecretString::from(DUMMY));
                retained = Arc::downgrade(&secret);
                if loss != Loss::DuringFinish {
                    assert!(!lease.continue_notification());
                }
                // Simulate an answer already queued by the renderer.
                Some(secret)
            });
            worker.join().unwrap();
            assert!(result.is_none());
            assert!(retained.upgrade().is_none());
        }
    }

    #[test]
    fn focus_during_answer_and_completion_validation_preserves_the_answer() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("daemon.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let worker = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut owner = None;
            loop {
                let command: Command =
                    serde_json::from_slice(&keyveil_daemon::read_frame(&mut reader).unwrap())
                        .unwrap();
                let done = matches!(
                    command,
                    Command::FinishInteraction { .. } | Command::Release { .. }
                );
                let event = match command {
                    Command::Request { id, .. } => {
                        owner = Some(id.clone());
                        Event::Granted { id }
                    }
                    Command::Poll => Event::Focus {
                        id: owner.clone().unwrap(),
                    },
                    Command::FinishInteraction { id } | Command::Release { id } => {
                        assert_eq!(Some(id), owner);
                        Event::Idle
                    }
                    _ => panic!("unexpected command"),
                };
                serde_json::to_writer(&mut stream, &event).unwrap();
                stream.write_all(b"\n").unwrap();
                if done {
                    break;
                }
            }
        });
        let mut validations = Vec::new();
        let result = agent(
            &path,
            || false,
            |signals| {
                for _ in 0..2 {
                    validations.push((
                        signals.validate(false),
                        signals.take_focus(),
                        signals.take_focus(),
                    ));
                }
                Some("answer")
            },
        );
        worker.join().unwrap();
        assert_eq!(validations, vec![(true, true, false); 2]);
        assert_eq!(result, Some("answer"));
    }

    #[test]
    fn focus_request_keeps_the_dialog_lease_and_is_consumed_once() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("daemon.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let worker = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let request: Command =
                serde_json::from_slice(&keyveil_daemon::read_frame(&mut reader).unwrap()).unwrap();
            let Command::Request { id, .. } = request else {
                panic!("expected request");
            };
            serde_json::to_writer(&mut stream, &Event::Granted { id: id.clone() }).unwrap();
            stream.write_all(b"\n").unwrap();
            let mut focused = false;
            loop {
                let command: Command =
                    serde_json::from_slice(&keyveil_daemon::read_frame(&mut reader).unwrap())
                        .unwrap();
                let finish = matches!(command, Command::FinishInteraction { .. });
                let event = match command {
                    Command::Poll if !focused => {
                        focused = true;
                        Event::Focus { id: id.clone() }
                    }
                    Command::Poll => Event::Granted { id: id.clone() },
                    Command::FinishInteraction { .. } => Event::Idle,
                    _ => panic!("unexpected command"),
                };
                serde_json::to_writer(&mut stream, &event).unwrap();
                stream.write_all(b"\n").unwrap();
                if finish {
                    break;
                }
            }
        });
        let result = interact(
            &path,
            Duration::from_secs(2),
            std::io::stdout(),
            |signals| {
                let started = Instant::now();
                while !signals.take_focus() {
                    assert!(started.elapsed() < Duration::from_secs(1));
                    thread::sleep(Duration::from_millis(5));
                }
                assert!(!signals.take_focus());
                assert!(!signals.revoked.load(Ordering::Acquire));
                Some(())
            },
        );
        assert_eq!(result, Some(()));
        worker.join().unwrap();
    }
}
