//! The only owner of a coordinator. Route-specific code gets effects, not a
//! socket or the ability to release the lease before the panel has exited.
use super::*;
use keyveil_daemon::lease::{EndResult, LeaseSession, Operation};
use std::{collections::VecDeque, sync::mpsc};

pub struct Runtime<R, P> {
    coordinator: RequestCoordinator<R>,
    lease: Option<LeaseSession>,
    open: mpsc::Sender<()>,
    panels: mpsc::Receiver<PanelEvent<P>>,
    panel: Option<P>,
    close: Option<Box<dyn FnOnce() + Send>>,
}

impl<R: Resolution, P> Runtime<R, P> {
    pub fn new(
        coordinator: RequestCoordinator<R>,
        lease: LeaseSession,
        open: mpsc::Sender<()>,
        panels: mpsc::Receiver<PanelEvent<P>>,
    ) -> Self {
        Self {
            coordinator,
            lease: Some(lease),
            open,
            panels,
            panel: None,
            close: None,
        }
    }

    pub fn phase(&self) -> &Phase<R> {
        self.coordinator.phase()
    }

    pub fn result(&self) -> Option<R> {
        self.coordinator.result()
    }

    pub fn panel(&self) -> Option<&P> {
        self.panel.as_ref()
    }

    fn panel_event(&mut self) -> Option<Event<R>> {
        if matches!(
            self.coordinator.ui,
            UiLifetime::NotOpened | UiLifetime::Exited
        ) {
            return None;
        }
        loop {
            match self.panels.try_recv() {
                Ok(PanelEvent::Ready { panel, close }) => {
                    if self.coordinator.ui == UiLifetime::CloseRequested {
                        close();
                    } else {
                        self.panel = Some(panel);
                        self.close = Some(close);
                    }
                }
                Ok(PanelEvent::Exited) | Err(mpsc::TryRecvError::Disconnected) => {
                    if self.panel.is_none() && self.coordinator.ui == UiLifetime::Opening {
                        return Some(Event::OpenFailed(Reason::Unavailable));
                    }
                    self.panel = None;
                    self.close = None;
                    return Some(Event::Ui(UiEvent::Exited));
                }
                Err(mpsc::TryRecvError::Empty) => return None,
            }
        }
    }

    pub fn next_event(&mut self) -> Option<Event<R>> {
        if let Some(event) = self.panel_event() {
            return Some(event);
        }
        self.lease
            .as_mut()?
            .next_event(Duration::ZERO)
            .map(Event::Lease)
    }

    pub fn dispatch(
        &mut self,
        event: Event<R>,
        mut apply: impl FnMut(Effect, Option<&P>) -> Option<Event<R>>,
    ) {
        let mut effects = VecDeque::from(self.coordinator.step(Instant::now(), event));
        while let Some(effect) = effects.pop_front() {
            let reply = match effect {
                Effect::Ui(UiEffect::Open) => {
                    if !self.lease.as_ref().is_some_and(LeaseSession::is_active) {
                        Some(Event::OpenFailed(Reason::LeaseLost))
                    } else if self.open.send(()).is_err() {
                        Some(Event::OpenFailed(Reason::Unavailable))
                    } else {
                        None
                    }
                }
                Effect::Ui(UiEffect::Close) => {
                    self.panel = None;
                    if let Some(close) = self.close.take() {
                        close();
                    }
                    None
                }
                Effect::PollQueued => {
                    if self
                        .lease
                        .as_mut()
                        .is_some_and(|lease| lease.poll_queued().is_ok())
                    {
                        None
                    } else {
                        Some(Event::ExecutionFailed(Reason::LeaseLost))
                    }
                }
                Effect::CheckLease(id) => {
                    if self
                        .lease
                        .as_mut()
                        .is_some_and(|lease| lease.submit(Operation::Check(id)).is_ok())
                    {
                        None
                    } else {
                        Some(Event::ExecutionFailed(Reason::LeaseLost))
                    }
                }
                Effect::TryCommit(a) => {
                    if let Some(exited) = self.panel_event() {
                        Some(exited)
                    } else if Instant::now() >= self.coordinator.deadline {
                        Some(Event::CommitDecided(a, Commit::Refused(Reason::Deadline)))
                    } else if !self.lease.as_ref().is_some_and(LeaseSession::is_active) {
                        Some(Event::CommitDecided(a, Commit::Refused(Reason::LeaseLost)))
                    } else {
                        apply(effect, self.panel())
                    }
                }
                Effect::EndLease(mode) => {
                    let result = self
                        .lease
                        .take()
                        .map_or(EndResult::Disconnected, |session| session.end(mode.into()));
                    Some(Event::LeaseEnded(result))
                }
                _ => apply(effect, self.panel()),
            };
            if let Some(event) = reply {
                effects.extend(self.coordinator.step(Instant::now(), event));
            }
        }
    }
}
