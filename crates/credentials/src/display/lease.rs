use keyveil_daemon::{Client, Command, Event, Kind};
use std::{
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

pub(super) fn interact<T>(
    path: &Path,
    timeout: Duration,
    render: impl FnOnce(Arc<AtomicBool>) -> Option<T>,
) -> Option<T> {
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
    let mut request = Command::Request {
        id: id.clone(),
        kind: Kind::Interaction,
        deadline_ms,
    };
    loop {
        if Instant::now() >= deadline {
            return None;
        }
        match client.send(&request).ok()? {
            Event::Granted { id: owner } if owner == id && Instant::now() < deadline => break,
            Event::Queued => {
                thread::sleep(POLL);
                request = Command::Poll;
            }
            _ => return None,
        }
    }

    // Keep the same connection alive even while Rune starts up and tears down.
    let revoked = Arc::new(AtomicBool::new(false));
    let answer = thread::scope(|scope| {
        let (stop, stopped) = mpsc::channel::<()>();
        let flag = revoked.clone();
        let client = &mut client;
        let owner = &id;
        scope.spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(POLL) {
                if Instant::now() >= deadline ||
                    !matches!(client.send(&Command::Poll), Ok(Event::Granted{id}) if id == *owner)
                {
                    flag.store(true, Ordering::Release);
                    break;
                }
            }
        });
        let result = render(revoked.clone());
        drop(stop);
        result
    });
    if answer.is_none() || revoked.load(Ordering::Acquire) || Instant::now() >= deadline {
        drop(answer);
        let _ = client.send(&Command::Release { id });
        return None;
    }
    match client.send(&Command::FinishInteraction { id }) {
        Ok(Event::Idle) if Instant::now() < deadline => answer,
        _ => None,
    }
}
