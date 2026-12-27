use keyveil_history::Reason;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

pub(super) struct Pending<T> {
    reply: mpsc::Receiver<T>,
    requested: Instant,
}

pub(super) fn poll<T>(
    pending: &mut Option<Pending<T>>,
    started: Instant,
    past_startup: bool,
    request: impl FnOnce(mpsc::Sender<T>),
) -> Result<Option<T>, Reason> {
    // Keep one callback in flight, including across lease and cancellation checks.
    let callback = pending.get_or_insert_with(|| {
        let (tx, rx) = mpsc::channel();
        request(tx);
        Pending {
            reply: rx,
            requested: Instant::now(),
        }
    });
    match callback.reply.try_recv() {
        Ok(snapshot) => {
            *pending = None;
            Ok(Some(snapshot))
        }
        // Service cancellation and completion between frames without cutting
        // the original per-callback allowance down to the owner's tick.
        Err(mpsc::TryRecvError::Empty)
            if past_startup
                || started.elapsed() < Duration::from_secs(5)
                || callback.requested.elapsed() < Duration::from_millis(350) =>
        {
            Ok(None)
        }
        Err(mpsc::TryRecvError::Empty) => Err(Reason::UiTimeout),
        Err(mpsc::TryRecvError::Disconnected) => Err(Reason::UiDisconnected),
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
    fn a_slow_frame_during_a_long_review_still_has_time_to_reply() {
        let started = Instant::now() - Duration::from_secs(8);
        let mut pending = None;
        let mut reply = None;
        assert_eq!(
            poll(&mut pending, started, false, |tx| reply = Some(tx)),
            Ok(None)
        );
        reply.unwrap().send("expanded").unwrap();
        assert_eq!(
            poll(&mut pending, started, false, |_| panic!(
                "duplicate request"
            )),
            Ok(Some("expanded"))
        );
    }

    #[test]
    fn missing_ui_reply_before_launch_fails_closed_after_startup() {
        let started = Instant::now() - Duration::from_secs(8);
        let (_tx, reply) = mpsc::channel();
        let mut pending = Some(Pending {
            reply,
            requested: Instant::now() - Duration::from_millis(350),
        });
        let result = poll::<()>(&mut pending, started, false, |_| {
            panic!("duplicate request")
        });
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
