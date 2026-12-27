//! Timing only. The coordinator keeps the single authoritative result.
use super::{Effect, ResultView, UiEffect};
use keyveil_core::Outcome;
use std::time::{Duration, Instant};

pub(super) enum ResultPresentation {
    Hidden,
    Requested,
    RunningSince(Instant),
    AwaitingFrameUntil(Instant),
    ShowAt(Instant),
    Shown,
}

impl ResultPresentation {
    const MIN_RUNNING: Duration = Duration::from_millis(300);
    const FRAME_TIMEOUT: Duration = Duration::from_secs(1);

    pub fn running(&mut self, effects: &mut Vec<Effect>) {
        if matches!(self, Self::Hidden) {
            *self = Self::Requested;
            effects.push(Effect::Ui(UiEffect::ShowRunning));
        }
    }

    pub fn schedule(&mut self, view: ResultView, now: Instant, effects: &mut Vec<Effect>) {
        if view.authentication_rejected
            || !matches!(view.outcome, Outcome::Success | Outcome::Failed)
        {
            *self = Self::ShowAt(now);
            return;
        }
        self.running(effects);
        *self = match *self {
            Self::RunningSince(at) => Self::ShowAt(at + Self::MIN_RUNNING),
            _ => Self::AwaitingFrameUntil(now + Self::FRAME_TIMEOUT),
        };
    }

    pub fn frame(&mut self, at: Instant) {
        match *self {
            Self::Requested => *self = Self::RunningSince(at),
            Self::AwaitingFrameUntil(limit) if at < limit => {
                *self = Self::ShowAt(at + Self::MIN_RUNNING);
            }
            _ => (),
        }
    }

    pub fn take_ready(&mut self, now: Instant) -> bool {
        if matches!(*self, Self::ShowAt(at) | Self::AwaitingFrameUntil(at) if now >= at) {
            *self = Self::Shown;
            true
        } else {
            false
        }
    }
}
