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
    transfer: std::sync::Mutex<Option<mpsc::Sender<()>>>,
}
impl LeaseSignals {
    pub fn continue_notification(&self) -> bool {
        let (tx, rx) = mpsc::channel();
        let Ok(mut pending) = self.transfer.lock() else {
            self.revoked.store(true, Ordering::Release);
            return false;
        };
        *pending = Some(tx);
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
                let command = if transfer.is_some() {
                    Command::ContinueNotification { id: owner.clone() }
                } else {
                    Command::Poll
                };
                match client.send(&command) {
                    Ok(Event::Granted { id }) if id == *owner => {
                        if let Some(sender) = transfer {
                            if disconnected(response) {
                                flag.revoked.store(true, Ordering::Release);
                                break;
                            }
                            // OpenSSH waits for EOF before the completion notification.
                            drop(response.take());
                            let _ = sender.send(());
                        }
                    }
                    Ok(Event::Focus { id }) if id == *owner => {
                        flag.focus.store(true, Ordering::Release);
                    }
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
