//! Per-request decisions for local and SSH sudo. No clocks, sockets or UI handles.
mod contract;
mod panel;
mod presentation;
mod review;
mod runtime;
#[cfg(test)]
pub(crate) mod tests;

use crate::execution::Report;
pub use contract::*;
use keyveil_daemon::lease::{self, CheckId, Loss};
use keyveil_history::Reason;
pub(crate) use panel::drive;
pub use panel::{PanelEvent, with_panel};
use presentation::ResultPresentation;
pub use runtime::Runtime;
use std::time::{Duration, Instant};

impl Resolution for Report {
    fn result_view(&self) -> Option<ResultView> {
        Some(ResultView {
            outcome: self.result,
            code: self.code,
            authentication_rejected: self.reason == Some(Reason::AuthenticationRejected),
        })
    }

    fn sudo_end(&self) -> SudoEnd {
        if self.stopped {
            SudoEnd::Release
        } else {
            SudoEnd::Disconnect
        }
    }
}

pub(crate) fn loss_reason(loss: Loss) -> Reason {
    match loss {
        Loss::Rejected => Reason::Rejected,
        Loss::Deadline => Reason::Deadline,
        Loss::QueueEnded | Loss::Revoked | Loss::Transport | Loss::Protocol => Reason::LeaseLost,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UiLifetime {
    NotOpened,
    Opening,
    Open,
    Dismissing,
    CloseRequested,
    Exited,
}

pub struct RequestCoordinator<R> {
    route: Route,
    deadline: Instant,
    phase: Phase<R>,
    ui: UiLifetime,
    granted: bool,
    focus: bool,
    visibility: Option<(Generation, bool)>,
    next_check: u64,
    presentation: ResultPresentation,
}

impl<R: Resolution> RequestCoordinator<R> {
    pub fn new(route: Route, deadline: Instant) -> Self {
        Self {
            route,
            deadline,
            phase: Phase::Acquiring,
            ui: UiLifetime::NotOpened,
            granted: false,
            focus: false,
            visibility: None,
            next_check: 0,
            presentation: ResultPresentation::Hidden,
        }
    }

    pub fn phase(&self) -> &Phase<R> {
        &self.phase
    }

    pub fn result(&self) -> Option<R> {
        match self.phase {
            Phase::Done(result) => Some(result),
            _ => None,
        }
    }

    /// Effects are ordered. TryCommit and the handoff after Won run in the same
    /// turn, before servicing more events from the UI, lease or execution.
    pub fn step(&mut self, now: Instant, event: Event<R>) -> Vec<Effect> {
        let mut effects = Vec::new();
        match event {
            Event::OpenFailed(_) if self.ui != UiLifetime::Opening => return effects,
            Event::OpenFailed(_) | Event::Ui(UiEvent::Exited) => self.ui = UiLifetime::Exited,
            // Esc has already invalidated the permit. Interrupt execution now,
            // then let the local UI finish its exit animation before quitting.
            Event::Ui(UiEvent::CancelRequested)
                if self.route == Route::Local
                    && self.ui == UiLifetime::Open
                    && now < self.deadline =>
            {
                self.ui = UiLifetime::Dismissing;
            }
            _ if self.ui == UiLifetime::Dismissing
                && (now >= self.deadline
                    || matches!(
                        event,
                        Event::Ui(UiEvent::Dismissed | UiEvent::Failed)
                            | Event::ExecutionFailed(Reason::UiDisconnected | Reason::UiTimeout)
                            | Event::Lease(lease::Event::Lost(_))
                            | Event::Withdrawn
                    )) =>
            {
                self.ui = UiLifetime::CloseRequested;
                effects.push(Effect::Ui(UiEffect::Close));
            }
            _ => (),
        }
        match self.phase {
            Phase::Done(_) => return effects,
            Phase::Ending(result) => {
                if matches!(event, Event::LeaseEnded(_)) {
                    self.phase = Phase::Done(result);
                }
                return effects;
            }
            Phase::Closing(result) => {
                self.close(result, &mut effects);
                return effects;
            }
            Phase::Interrupting => {
                if let Event::Settled(result) = event {
                    self.close(result, &mut effects);
                }
                return effects;
            }
            _ => (),
        }

        // A complete result is authoritative even if shutdown and completion race.
        if let (Phase::Committed, Event::Settled(result)) = (self.phase, event) {
            if let Some(view) = result.result_view()
                && now < self.deadline
            {
                self.phase = Phase::PresentingResult(result);
                self.presentation.schedule(view, now, &mut effects);
                self.show_if_ready(now, &mut effects);
            } else {
                self.close(result, &mut effects);
            }
            return effects;
        }
        // The permit has already been consumed. Do not leave a winning attempt
        // half committed if the clock advances between the check and its reply.
        if let (Phase::Reviewing(Review::Committing(a)), Event::CommitDecided(b, Commit::Won)) =
            (self.phase, event)
            && a == b
        {
            self.phase = Phase::Committed;
            return vec![Effect::StartCommitted(a)];
        }
        let interrupted = match event {
            _ if now >= self.deadline => Some(Reason::Deadline),
            Event::Lease(lease::Event::Lost(loss)) => Some(loss_reason(loss)),
            Event::Withdrawn | Event::Ui(UiEvent::CancelRequested | UiEvent::Dismissed) => {
                Some(Reason::User)
            }
            Event::Ui(UiEvent::Exited | UiEvent::Failed) => Some(Reason::UiDisconnected),
            Event::OpenFailed(reason) | Event::ExecutionFailed(reason) => Some(reason),
            _ => None,
        };
        if let Some(reason) = interrupted {
            if let Phase::PresentingResult(result) = self.phase {
                self.close(result, &mut effects);
            } else {
                self.interrupt(reason, &mut effects);
            }
            return effects;
        }
        match (self.phase, event) {
            (Phase::Acquiring, Event::Lease(lease::Event::Queued)) => {
                effects.push(Effect::PollQueued)
            }
            (Phase::Acquiring, Event::Lease(lease::Event::Granted)) => {
                self.granted = true;
                if self.route == Route::Local {
                    self.phase = Phase::Binding;
                    effects.push(Effect::BindLocal);
                } else {
                    self.open(&mut effects);
                }
            }
            (Phase::Binding, Event::Bound(Ok(()))) => self.open(&mut effects),
            (Phase::Binding, Event::Bound(Err(reason))) => self.interrupt(reason, &mut effects),
            (_, Event::Lease(lease::Event::Focus)) if self.granted => {
                if self.ui == UiLifetime::Open {
                    effects.push(Effect::Ui(UiEffect::Focus));
                } else {
                    self.focus = true;
                }
            }
            (Phase::Reviewing(review), _) => self.review(review, event, &mut effects),
            (Phase::Committed, Event::RunningObserved) => self.presentation.running(&mut effects),
            (
                Phase::Committed | Phase::PresentingResult(_),
                Event::Ui(UiEvent::RunningPresented(at)),
            ) => {
                self.presentation.frame(at);
            }
            _ => (),
        }
        self.show_if_ready(now, &mut effects);
        effects
    }

    fn open(&mut self, effects: &mut Vec<Effect>) {
        self.ui = UiLifetime::Opening;
        self.phase = Phase::Reviewing(Review::AwaitingVisibility);
        effects.push(Effect::Ui(UiEffect::Open));
    }

    fn interrupt(&mut self, reason: Reason, effects: &mut Vec<Effect>) {
        self.phase = Phase::Interrupting;
        self.close_ui(effects);
        effects.push(Effect::Interrupt(reason));
    }

    fn close_ui(&mut self, effects: &mut Vec<Effect>) {
        if matches!(self.ui, UiLifetime::Opening | UiLifetime::Open) {
            self.ui = UiLifetime::CloseRequested;
            effects.push(Effect::Ui(UiEffect::Close));
        }
    }

    fn close(&mut self, result: R, effects: &mut Vec<Effect>) {
        self.close_ui(effects);
        if matches!(self.ui, UiLifetime::CloseRequested | UiLifetime::Dismissing) {
            self.phase = Phase::Closing(result);
        } else {
            self.phase = Phase::Ending(result);
            let end = if self.granted {
                result.sudo_end()
            } else {
                SudoEnd::Disconnect
            };
            effects.push(Effect::EndLease(end));
        }
    }

    fn show_if_ready(&mut self, now: Instant, effects: &mut Vec<Effect>) {
        if let Phase::PresentingResult(result) = self.phase
            && let Some(view) = result.result_view()
            && self.presentation.take_ready(now)
        {
            effects.push(Effect::Ui(UiEffect::ShowResult(view)));
        }
    }
}
