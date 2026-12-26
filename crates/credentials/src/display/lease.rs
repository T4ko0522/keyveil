use keyveil_daemon::{Client, Command, Event, Kind};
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
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
pub(super) struct LeaseSignals {
    pub revoked: AtomicBool,
    focus: AtomicBool,
    transfer: std::sync::Mutex<Option<(bool, mpsc::Sender<()>)>>,
}
impl LeaseSignals {
    pub fn continue_notification(&self) -> bool {
        self.validate(true)
    }
    pub fn validate(&self, transfer: bool) -> bool {
        let (tx, rx) = mpsc::channel();
        let Ok(mut pending) = self.transfer.lock() else {
            self.revoked.store(true, Ordering::Release);
            return false;
        };
        *pending = Some((transfer, tx));
        drop(pending);
        rx.recv_timeout(Duration::from_secs(1)).is_ok() && !self.revoked.load(Ordering::Acquire)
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
    let deadline = Instant::now().checked_add(timeout)?;
    let end = SystemTime::now()
        .checked_add(timeout)?
        .duration_since(UNIX_EPOCH)
        .ok()?;
    let deadline_ms = u64::try_from(end.as_millis()).ok()?;
    let id = format!(
        "{}-{}-{}",
        std::process::id(),
        deadline_ms,
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    let mut client = Client::connect(path).ok()?;
    let revoked = Arc::new(LeaseSignals::default());
    let mut request = Command::Request {
        id: id.clone(),
        kind,
        deadline_ms,
    };
    loop {
        if Instant::now() >= deadline || disconnected(&response) {
            return None;
        }
        match client.send(&request).ok()? {
            Event::Granted { id: owner }
                if owner == id && Instant::now() < deadline && !disconnected(&response) =>
            {
                break;
            }
            Event::Queued => {
                thread::sleep(POLL);
                request = Command::Poll;
            }
            _ => return None,
        }
    }

    // Keep the same connection alive even while Rune starts up and tears down.
    let answer = thread::scope(|scope| {
        let (stop, stopped) = mpsc::channel::<()>();
        let flag = revoked.clone();
        let client = &mut client;
        let owner = &id;
        let response = &mut response;
        scope.spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(POLL) {
                if Instant::now() >= deadline || disconnected(response) {
                    flag.revoked.store(true, Ordering::Release);
                    break;
                }
                let transfer = match flag.transfer.lock() {
                    Ok(mut pending) => pending.take(),
                    Err(_) => {
                        flag.revoked.store(true, Ordering::Release);
                        break;
                    }
                };
                let command = if matches!(transfer, Some((true, _))) {
                    Command::ContinueNotification { id: owner.clone() }
                } else {
                    Command::Poll
                };
                let focused = match client.send(&command) {
                    Ok(Event::Granted { id }) if id == *owner => false,
                    Ok(Event::Focus { id }) if id == *owner => true,
                    _ => {
                        flag.revoked.store(true, Ordering::Release);
                        break;
                    }
                };
                if focused {
                    flag.focus.store(true, Ordering::Release);
                }
                if let Some((finish, sender)) = transfer {
                    if Instant::now() >= deadline || disconnected(response) {
                        flag.revoked.store(true, Ordering::Release);
                        break;
                    }
                    // OpenSSH waits for EOF before the completion notification.
                    if finish {
                        drop(response.take());
                    }
                    let _ = sender.send(());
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
    {
        drop(answer);
        let _ = client.send(&Command::Release { id });
        return None;
    }
    match client.send(&Command::FinishInteraction { id }) {
        Ok(Event::Idle) if Instant::now() < deadline && !disconnected(&response) => answer,
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufReader, Write},
        os::unix::net::UnixListener,
    };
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
