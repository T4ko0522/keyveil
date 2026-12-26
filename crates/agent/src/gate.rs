use crate::Outcome;
use std::process::ExitStatus;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthenticationState {
    Unknown,
    Accepted,
    Rejected,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionState {
    NotStarted,
    LaunchRequested,
    Running,
    CancellationRequested,
    Finished(Outcome),
}
/// A launch gate has a single owner and cannot be duplicated.
/// ```compile_fail
/// let gate = keyveil_agent::LaunchGate::new(false);
/// let duplicate = gate.clone();
/// ```
#[derive(Debug)]
pub struct LaunchGate {
    deadline: Option<u64>,
    remaining: u64,
    cancelled: bool,
    pub(super) execution: ExecutionState,
    authentication: AuthenticationState,
    exit_code: Option<i32>,
}
impl LaunchGate {
    pub fn new(cache: bool) -> Self {
        Self {
            deadline: None,
            remaining: if cache { 3000 } else { 0 },
            cancelled: false,
            execution: ExecutionState::NotStarted,
            authentication: AuthenticationState::Unknown,
            exit_code: None,
        }
    }
    pub fn presented(&mut self, timestamp: Option<u64>, now_ms: u64) -> Result<(), &'static str> {
        if timestamp.is_none()
            || self.cancelled
            || self.execution != ExecutionState::NotStarted
            || self.deadline.is_some()
        {
            return Err("presentation rejected");
        }
        self.deadline = Some(
            now_ms
                .checked_add(self.remaining)
                .ok_or("presentation deadline overflow")?,
        );
        Ok(())
    }
    pub fn hold(&mut self, now_ms: u64) {
        if self.execution == ExecutionState::NotStarted {
            self.remaining = self.remaining_ms(now_ms);
            self.deadline = None;
        }
    }
    pub fn remaining_ms(&self, now_ms: u64) -> u64 {
        self.deadline
            .map_or(self.remaining, |deadline| deadline.saturating_sub(now_ms))
    }
    pub fn needs_presentation(&self) -> bool {
        !self.cancelled && self.execution == ExecutionState::NotStarted && self.deadline.is_none()
    }
    pub fn ready(&self, now_ms: u64) -> bool {
        !self.cancelled
            && self.execution == ExecutionState::NotStarted
            && self.deadline.is_some_and(|d| now_ms >= d)
    }
    pub fn cancel(&mut self) {
        if matches!(self.execution, ExecutionState::Finished(_)) {
            return;
        }
        self.cancelled = true;
        self.execution = if self.execution == ExecutionState::NotStarted {
            ExecutionState::Finished(Outcome::Cancelled)
        } else {
            ExecutionState::CancellationRequested
        };
    }
    /// Commits the launch attempt. Target execution still needs a separate observation.
    pub fn mark_started(&mut self, now_ms: u64) -> Result<(), &'static str> {
        if !self.ready(now_ms) {
            return Err("launch prohibited");
        }
        self.execution = ExecutionState::LaunchRequested;
        Ok(())
    }
    pub fn execution(&self) -> ExecutionState {
        self.execution
    }
    pub fn authentication(&self) -> AuthenticationState {
        self.authentication
    }
    pub fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }
    pub fn observe_execution_started(&mut self) -> Result<(), &'static str> {
        if self.execution != ExecutionState::LaunchRequested
            || self.authentication == AuthenticationState::Rejected
        {
            return Err("start observation out of order");
        }
        self.execution = ExecutionState::Running;
        Ok(())
    }
    pub fn observe_authentication(&mut self, accepted: bool) -> Result<(), &'static str> {
        if self.authentication != AuthenticationState::Unknown
            || self.execution != ExecutionState::LaunchRequested
        {
            return Err("authentication observation out of order");
        }
        self.authentication = if accepted {
            AuthenticationState::Accepted
        } else {
            AuthenticationState::Rejected
        };
        Ok(())
    }
    pub fn observe_exit(&mut self, status: ExitStatus) -> Result<(), &'static str> {
        let outcome = match self.execution {
            ExecutionState::Running | ExecutionState::LaunchRequested => match status.code() {
                Some(0) if self.authentication == AuthenticationState::Rejected => Outcome::Unknown,
                Some(0) => Outcome::Success,
                Some(_) => Outcome::Failed,
                None => Outcome::Unknown,
            },
            ExecutionState::CancellationRequested => Outcome::Unknown,
            _ => return Err("exit observation out of order"),
        };
        self.exit_code = status.code();
        self.execution = ExecutionState::Finished(outcome);
        Ok(())
    }
    pub fn observe_stopped(&mut self, confirmed: bool) -> Result<(), &'static str> {
        if self.execution != ExecutionState::CancellationRequested {
            return Err("stop observation out of order");
        }
        self.execution = ExecutionState::Finished(if confirmed {
            Outcome::Cancelled
        } else {
            Outcome::Unknown
        });
        Ok(())
    }
}
