//! Launch commitment and result classification, shared with the bounded harness.
use keyveil_agent::{ExecutionState, LaunchGate};
use keyveil_core::Outcome;
use keyveil_history::Reason;
use std::process::ExitStatus;
#[cfg(any(test, kani))]
#[path = "properties.rs"]
mod properties;

#[derive(Clone, Copy, Debug)]
pub struct Report {
    pub result: Outcome,
    pub code: Option<i32>,
    pub reason: Option<Reason>,
    pub stopped: bool,
}
impl Report {
    pub fn interrupted(reason: Reason, stopped: bool) -> Self {
        let result = if !stopped {
            Outcome::Unknown
        } else {
            match reason {
                Reason::User => Outcome::Cancelled,
                Reason::Deadline => Outcome::Expired,
                Reason::LeaseLost => Outcome::Disconnected,
                _ => Outcome::Failed,
            }
        };
        Self {
            result,
            code: None,
            stopped,
            reason: Some(reason),
        }
    }
    pub(crate) fn exited(gate: &mut LaunchGate, status: ExitStatus) -> Self {
        let result = match gate.observe_exit(status).map(|_| gate.execution()) {
            Ok(ExecutionState::Finished(result)) => result,
            _ => Outcome::Unknown,
        };
        Self {
            result,
            code: status.code(),
            stopped: true,
            reason: match result {
                Outcome::Unknown => Some(Reason::Unverified),
                Outcome::Failed
                    if gate.authentication() == keyveil_agent::AuthenticationState::Rejected =>
                {
                    Some(Reason::AuthenticationRejected)
                }
                _ => None,
            },
        }
    }
    pub fn status(self) -> u8 {
        self.code
            .filter(|&code| code != 0 || self.result == Outcome::Success)
            .map(|code| code as u8)
            .unwrap_or(match self.result {
                Outcome::Cancelled => 130,
                Outcome::Expired => 124,
                _ => 1,
            })
    }
}

pub(crate) fn commit_launch(
    gate: &mut LaunchGate,
    elapsed: u64,
    now: u64,
    deadline: u64,
    commit: impl FnOnce() -> bool,
) -> Result<bool, Reason> {
    if now >= deadline {
        return Err(Reason::Deadline);
    }
    if !gate.ready(elapsed) {
        return Err(Reason::Unavailable);
    }
    if !commit() {
        gate.hold(elapsed);
        return Ok(false);
    }
    gate.mark_started(elapsed)
        .map_err(|_| Reason::Unavailable)?;
    Ok(true)
}
