use keyveil_history::Reason;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

pub(super) fn poll<T>(
    pending: &mut Option<mpsc::Receiver<T>>,
    started: Instant,
    past_startup: bool,
    request: impl FnOnce(mpsc::Sender<T>),
) -> Result<Option<T>, Reason> {
    // Keep one callback in flight, including across lease and cancellation checks.
    let rx = pending.get_or_insert_with(|| {
        let (tx, rx) = mpsc::channel();
        request(tx);
        rx
    });
    match rx.recv_timeout(Duration::from_millis(350)) {
        Ok(snapshot) => {
            *pending = None;
            Ok(Some(snapshot))
        }
        Err(mpsc::RecvTimeoutError::Timeout)
            if past_startup || started.elapsed() < Duration::from_secs(5) =>
        {
            Ok(None)
        }
        Err(mpsc::RecvTimeoutError::Timeout) => Err(Reason::UiTimeout),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(Reason::UiDisconnected),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launched_request_keeps_waiting_for_the_same_ui_reply_after_startup() {
        let started = Instant::now() - Duration::from_secs(8);
        let mut pending = None;
        let mut reply = None;
        let result = poll(&mut pending, started, true, |tx| reply = Some(tx));
        assert_eq!(result, Ok(None));
        reply.unwrap().send("closed").unwrap();
        assert_eq!(
            poll(&mut pending, started, true, |_| panic!("duplicate request")),
            Ok(Some("closed"))
        );
    }

    #[test]
    fn missing_ui_reply_before_launch_fails_closed_after_startup() {
        let started = Instant::now() - Duration::from_secs(8);
        let mut reply = None;
        let result = poll::<()>(&mut None, started, false, |tx| reply = Some(tx));
        assert_eq!(result, Err(Reason::UiTimeout));
    }

    #[test]
    fn ui_disconnect_is_terminal_even_after_launch() {
        for launched in [false, true] {
            let result = poll::<()>(&mut None, Instant::now(), launched, drop);
            assert_eq!(result, Err(Reason::UiDisconnected));
        }
    }
}
