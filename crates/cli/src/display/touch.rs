use super::{snapshot, status};
use crate::request::{PanelEvent, with_panel};
use keyveil_daemon::{
    Client, Kind, TouchEvent, confirms_touch,
    lease::{End, Event, LeaseSession, Spec},
    read_frame,
};
use keyveil_overlay::{Event as Input, OverlayState, ui};
use std::{
    io::BufRead,
    sync::mpsc,
    time::{Duration, Instant},
};

pub(super) fn waiting_finished(mut input: impl BufRead) -> bool {
    read_frame(&mut input).is_ok_and(|line| line == b"ended\n")
}

pub(super) fn confirmed(mut input: impl BufRead, id: &str) -> bool {
    let Ok(frame) = read_frame(&mut input) else {
        return false;
    };
    let Some(request) = frame
        .strip_prefix(b"confirmed ")
        .and_then(|s| s.strip_suffix(b"\n"))
        .and_then(|s| std::str::from_utf8(s).ok())
    else {
        return false;
    };
    confirms_touch(
        &TouchEvent::Confirmed {
            request: request.into(),
        },
        id,
    )
}

const TICK: Duration = Duration::from_millis(35);

enum Opening {
    Ready {
        panel: ui::Panel,
        close: Box<dyn FnOnce() + Send>,
        confirmation: Option<Input>,
    },
    Withdrawn,
    Failed,
}

fn wait_for_panel(
    events: &mpsc::Receiver<PanelEvent<ui::Panel>>,
    input: &mpsc::Receiver<Input>,
    active: impl Fn() -> bool,
) -> Opening {
    let mut confirmation = None;
    while active() {
        match input.try_recv() {
            Ok(Input::Close) => return Opening::Withdrawn,
            Ok(event) => confirmation = Some(event),
            Err(_) => (),
        }
        match events.recv_timeout(TICK) {
            Ok(PanelEvent::Ready { panel, close }) => {
                return Opening::Ready {
                    panel,
                    close,
                    confirmation,
                };
            }
            Err(mpsc::RecvTimeoutError::Timeout) => (),
            _ => break,
        }
    }
    Opening::Failed
}

pub(super) fn show(
    id: String,
    kind: Kind,
    mut state: OverlayState,
    output: keyveil_core::Overlay,
    input: mpsc::Receiver<Input>,
) -> u8 {
    let Ok(socket) = keyveil_daemon::socket_path() else {
        return 1;
    };
    let deadline = Instant::now() + Duration::from_secs(120);
    let Ok(spec) = Spec::new(id, kind, deadline, Duration::from_millis(50), TICK) else {
        return 1;
    };
    let Ok(client) = Client::connect(&socket) else {
        return 1;
    };
    let mut confirmed = false;
    let mut queued = false;
    let Ok(mut lease) = LeaseSession::start(client, spec) else {
        return 1;
    };
    loop {
        if let Ok(event) = input.try_recv() {
            if queued || !matches!(event, Input::TouchConfirmed | Input::WaitingFinished) {
                lease.end(End::Disconnect);
                return 0;
            }
            confirmed = true;
            state.event(event);
        }
        match lease.next_event(TICK) {
            Some(Event::Granted) if lease.is_active() => {
                if queued && input.try_recv().is_ok() {
                    lease.end(End::Release);
                    return 0;
                }
                break;
            }
            Some(Event::Queued) => {
                if confirmed || input.try_recv().is_ok() {
                    lease.end(End::Disconnect);
                    return 0;
                }
                if lease.poll_queued().is_err() {
                    return 1;
                }
                queued = true;
            }
            None => (),
            _ => return 1,
        }
    }

    let status = status::Subscription::start(socket);
    let active = &mut lease;
    let result = with_panel(state, output, move |open, events| {
        let lease = active;
        if !lease.is_active() || open.send(()).is_err() {
            return 1;
        }
        let (panel, close, mut confirmation) =
            match wait_for_panel(&events, &input, || lease.is_active()) {
                Opening::Ready {
                    panel,
                    close,
                    confirmation,
                } => (panel, close, confirmation),
                Opening::Withdrawn => return 0,
                Opening::Failed => return 1,
            };
        let started = Instant::now();
        let mut confirmed_at = confirmed.then_some(started);
        let mut pending = None;
        let code = loop {
            if !matches!(events.try_recv(), Err(mpsc::TryRecvError::Empty)) || !lease.is_active() {
                break 1;
            }
            match lease.next_event(TICK) {
                Some(Event::Focus) => ui::focus(&panel),
                Some(Event::Lost(_)) => break 1,
                _ => (),
            }
            if let Some(event) = confirmation.take().or_else(|| input.try_recv().ok()) {
                if matches!(event, Input::TouchConfirmed | Input::WaitingFinished) {
                    confirmed_at = Some(Instant::now());
                }
                panel.update(move |s, _| s.event(event));
            }
            if confirmed_at.is_some_and(|t| t.elapsed() >= Duration::from_millis(800)) {
                confirmed_at = None;
                panel.update(|s, _| s.event(Input::Close));
            }
            if let Some(update) = status.take() {
                panel.update(move |s, _| status::apply(s, update));
            }
            match snapshot::poll(&mut pending, started, false, |reply| {
                panel.update_if(move |s, _| {
                    let _ = reply.send(ui::finished(s));
                    false
                });
            }) {
                Ok(Some(true)) => break 0,
                Err(_) => break 1,
                _ => (),
            }
        };
        close();
        code
    });
    lease.end(End::Release);
    result.unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_or_revocation_does_not_wait_for_a_slow_panel_startup() {
        for withdrawn in [true, false] {
            let (_opening, events) = mpsc::channel();
            let (source, input) = mpsc::channel();
            if withdrawn {
                source.send(Input::Close).unwrap();
            }
            let result = wait_for_panel(&events, &input, || withdrawn);
            assert!(matches!(
                (withdrawn, result),
                (true, Opening::Withdrawn) | (false, Opening::Failed)
            ));
        }
    }

    #[test]
    fn only_an_explicit_confirmation_for_this_request_counts() {
        for data in [
            "",
            "confirmed b\n",
            "confirmed a",
            "ended a\n",
            "confirmed a b\n",
        ] {
            assert!(!confirmed(data.as_bytes(), "a"));
        }
        assert!(confirmed(&b"confirmed a\n"[..], "a"));
    }

    #[test]
    fn waiting_completion_requires_an_explicit_end_frame() {
        for input in ["", "ended", "cancelled\n", "confirmed a\n"] {
            assert!(!waiting_finished(input.as_bytes()));
        }
        assert!(waiting_finished(&b"ended\n"[..]));
    }
}
