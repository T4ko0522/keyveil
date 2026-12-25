//! One owner serializes presentation, startup, completion and cancellation.
use crate::sudo::Sudo;
use keyveil_agent::{ExecutionState, Invocation, LaunchGate};
use keyveil_core::Outcome;
use keyveil_history::Reason;
use keyveil_overlay::{OverlayState, Scene};
use std::{process::ExitStatus, time::Instant};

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
    fn exited(gate: &mut LaunchGate, status: ExitStatus) -> Self {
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
            .map(|code| code as u8)
            .unwrap_or(match self.result {
                Outcome::Cancelled => 130,
                Outcome::Expired => 124,
                _ => 1,
            })
    }
    pub fn display(self, state: &mut OverlayState) {
        state.scene = match self.result {
            Outcome::Success => Scene::Success,
            Outcome::Unknown => Scene::Unknown,
            _ => Scene::Error,
        };
        state.collapsed = self.result == Outcome::Success;
        if let Some(code) = self.code {
            let label = if state.japanese {
                "終了コード"
            } else {
                "Exit code"
            };
            state.details = format!("{label} {code}\n{}", state.details);
            if self.reason == Some(Reason::AuthenticationRejected) {
                let message = if state.japanese {
                    "認証拒否"
                } else {
                    "Authentication rejected"
                };
                state.details.insert_str(0, &format!("{message} · "));
            }
        }
    }
}

pub struct Execution {
    invocation: Invocation,
    cache: bool,
    may_delegate: bool,
    gate: LaunchGate,
    child: Option<Sudo>,
    origin: Option<Instant>,
}
impl Execution {
    pub fn new(invocation: Invocation, cache: bool) -> Self {
        Self {
            invocation,
            cache,
            may_delegate: false,
            gate: LaunchGate::new(cache),
            child: None,
            origin: None,
        }
    }
    pub fn plugin(invocation: Invocation) -> Self {
        Self {
            may_delegate: true,
            ..Self::new(invocation, false)
        }
    }
    fn stop_confirmed(&self, launched: bool, local_stopped: bool) -> bool {
        // A worker can hand off work to a system service before we see its PID.
        // Stopping our user service is then insufficient evidence of cancellation.
        local_stopped && !(self.may_delegate && launched)
    }
    // Called only on a timestamped presentation for the expanded request.
    pub fn presented(&mut self, time: Instant, origin: Instant) -> Result<(), Reason> {
        let ms = time.duration_since(origin).as_millis() as u64;
        self.gate
            .presented(Some(ms), ms)
            .map_err(|_| Reason::Unavailable)?;
        self.origin = Some(origin);
        Ok(())
    }
    pub fn countdown(&self) -> Option<u8> {
        if !self.cache || self.child.is_some() {
            return None;
        }
        let ms = self.origin?.elapsed().as_millis() as u64;
        Some(self.gate.remaining_ms(ms).div_ceil(1000) as u8)
    }
    pub fn hold(&mut self, elapsed: u64) {
        self.gate.hold(elapsed);
    }
    pub fn launched(&self) -> bool {
        self.child.is_some()
    }
    pub fn needs_presentation(&self) -> bool {
        self.gate.needs_presentation()
    }
    pub fn running(&self) -> bool {
        self.gate.execution() == ExecutionState::Running
    }
    pub fn poll(
        &mut self,
        id: &str,
        elapsed: u64,
        expanded: bool,
        permit: &keyveil_overlay::LaunchPermit,
    ) -> Result<Option<Report>, Reason> {
        if !expanded {
            self.hold(elapsed);
        }
        if self.gate.ready(elapsed) {
            let mut child =
                Sudo::prepare(&self.invocation, self.cache, id).map_err(|_| Reason::Unavailable)?;
            if !permit.commit() {
                self.hold(elapsed);
                return Ok(None);
            }
            self.gate
                .mark_started(elapsed)
                .map_err(|_| Reason::Unavailable)?;
            child.launch().map_err(|_| Reason::Unavailable)?;
            self.child = Some(child);
        }
        let Some(child) = self.child.as_mut() else {
            return Ok(None);
        };
        if self.gate.execution() == ExecutionState::LaunchRequested && child.started() {
            self.gate
                .observe_execution_started()
                .map_err(|_| Reason::Unavailable)?;
        }
        let Some(status) = child.try_wait().map_err(|_| Reason::Unavailable)? else {
            return Ok(None);
        };
        if self.gate.execution() == ExecutionState::LaunchRequested
            && status.code() == Some(1)
            && child.authentication_rejected()
        {
            self.gate
                .observe_authentication(false)
                .map_err(|_| Reason::Unavailable)?;
        }
        let mut report = Report::exited(&mut self.gate, status);
        if !child.cancel() {
            report.stopped = false;
            report.result = Outcome::Unknown;
            report.reason = Some(Reason::Unverified);
        }
        self.child.take();
        Ok(Some(report))
    }
    pub fn stop(&mut self, reason: Reason) -> Report {
        self.gate.cancel();
        let local_stopped = self.child.as_mut().is_none_or(Sudo::cancel);
        let confirmed = self.stop_confirmed(self.launched(), local_stopped);
        if self.child.is_some() {
            let _ = self.gate.observe_stopped(confirmed);
        }
        Report::interrupted(reason, confirmed)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn signal_without_an_exit_code_remains_unknown() {
        let mut gate = LaunchGate::new(false);
        gate.presented(Some(1), 1).unwrap();
        gate.mark_started(1).unwrap();
        gate.observe_execution_started().unwrap();
        let report = Report::exited(&mut gate, ExitStatus::from_raw(9));
        assert_eq!(report.result, Outcome::Unknown);
        assert_eq!(report.code, None);
    }
    #[test]
    fn explicit_authentication_rejection_is_not_an_unknown_exit() {
        let mut gate = LaunchGate::new(false);
        gate.presented(Some(5), 5).unwrap();
        gate.mark_started(5).unwrap();
        gate.observe_authentication(false).unwrap();
        let report = Report::exited(&mut gate, ExitStatus::from_raw(1 << 8));
        assert_eq!(report.result, Outcome::Failed);
        let mut state = OverlayState::new(Scene::Agent);
        state.japanese = true;
        report.display(&mut state);
        assert!(state.details.contains("認証拒否"));
    }

    #[test]
    fn authenticated_zero_exit_displays_success_and_preserves_the_exit_code() {
        let mut gate = LaunchGate::new(false);
        gate.presented(Some(5), 5).unwrap();
        gate.mark_started(5).unwrap();
        gate.observe_authentication(true).unwrap();
        gate.observe_execution_started().unwrap();
        let report = Report::exited(&mut gate, ExitStatus::from_raw(0));
        assert_eq!(report.result, Outcome::Success);
        assert_eq!(report.code, Some(0));
        assert_eq!(report.status(), 0);
        assert_eq!(report.reason, None);
        assert!(report.stopped);

        let mut state = OverlayState::new(Scene::Running);
        state.japanese = true;
        state.details = "構成を適用".into();
        report.display(&mut state);
        assert_eq!(state.scene, Scene::Success);
        assert!(state.collapsed);
        assert!(!state.closed);
        assert_eq!(state.details, "終了コード 0\n構成を適用");
    }
    #[test]
    fn exit_without_start_classifies_the_exit_code_without_claiming_authentication() {
        for code in [0, 1, 7] {
            let mut gate = LaunchGate::new(false);
            gate.presented(Some(5), 5).unwrap();
            gate.mark_started(5).unwrap();
            let report = Report::exited(&mut gate, ExitStatus::from_raw(code << 8));
            assert_eq!(
                report.result,
                if code == 0 {
                    Outcome::Success
                } else {
                    Outcome::Failed
                }
            );
            assert_eq!(
                gate.authentication(),
                keyveil_agent::AuthenticationState::Unknown
            );
            assert_eq!(report.code, Some(code));
            assert_eq!(report.status(), code as u8);
        }
    }
    #[test]
    fn dismissing_a_result_preserves_the_observation() {
        let mut gate = LaunchGate::new(false);
        gate.presented(Some(5), 5).unwrap();
        gate.mark_started(5).unwrap();
        gate.observe_execution_started().unwrap();
        let report = Report::exited(&mut gate, ExitStatus::from_raw(7 << 8));
        assert_eq!(report.result, Outcome::Failed);
        assert_eq!(report.status(), 7);
        assert_eq!(report.reason, None);
    }
    #[test]
    fn unconfirmed_stop_never_claims_cancellation() {
        let inv = Invocation::parse(
            &["--impact", "change", "--", "/bin/worker"].map(str::to_owned),
            "/".into(),
        )
        .unwrap();
        let plugin = Execution::plugin(inv.clone());
        assert!(plugin.stop_confirmed(false, true));
        assert!(!plugin.stop_confirmed(true, true));
        assert!(Execution::new(inv, false).stop_confirmed(true, true));
        assert_eq!(
            Report::interrupted(Reason::User, false).result,
            Outcome::Unknown
        );
        assert_eq!(Report::interrupted(Reason::User, true).status(), 130);
        assert_eq!(
            Report::interrupted(Reason::LeaseLost, true).result,
            Outcome::Disconnected
        );
    }
}

#[cfg(test)]
mod hold_tests {
    use super::*;
    #[test]
    fn cancellation_and_expiry_during_hold_prevent_resume() {
        for cache in [false, true] {
            for reason in [Reason::User, Reason::Deadline, Reason::LeaseLost] {
                let inv = Invocation::parse(
                    &["--impact", "test", "--", "/bin/true"].map(String::from),
                    "/tmp".into(),
                )
                .unwrap();
                let mut execution = Execution::new(inv, cache);
                let origin = Instant::now();
                execution.presented(origin, origin).unwrap();
                execution.hold(1000);
                let report = execution.stop(reason);
                assert!(report.stopped);
                assert!(!execution.needs_presentation());
                assert!(execution.presented(origin, origin).is_err());
                assert!(!execution.gate.ready(10000));
            }
        }
    }
    #[test]
    fn hold_freezes_countdown_until_new_presentation() {
        let inv = Invocation::parse(
            &["--impact", "test", "--", "/bin/true"].map(String::from),
            "/tmp".into(),
        )
        .unwrap();
        for cache in [false, true] {
            let mut execution = Execution::new(inv.clone(), cache);
            let origin = Instant::now();
            assert!(execution.needs_presentation());
            execution.presented(origin, origin).unwrap();
            execution.hold(1000);
            assert!(execution.needs_presentation());
            assert!(!execution.launched());
            assert!(!execution.gate.ready(10000));
            execution
                .presented(origin + std::time::Duration::from_secs(10), origin)
                .unwrap();
            assert!(!execution.needs_presentation());
            assert_eq!(
                execution.gate.remaining_ms(10000),
                if cache { 2000 } else { 0 }
            );
        }
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    use std::time::Duration;

    fn execution(cache: bool) -> Execution {
        let invocation = Invocation::parse(
            &["--impact", "test", "--", "/bin/true"].map(String::from),
            "/tmp".into(),
        )
        .unwrap();
        Execution::new(invocation, cache)
    }

    #[test]
    fn polling_without_presentation_never_attempts_startup() {
        for cache in [false, true] {
            let mut execution = execution(cache);
            let mut state = OverlayState::new(Scene::Agent);
            let permit = state.launch_permit();
            for elapsed in [0, 500, 5000, 120_000] {
                assert!(
                    execution
                        .poll("presentation-fixture", elapsed, true, &permit)
                        .unwrap()
                        .is_none()
                );
                assert!(!execution.launched());
                assert!(execution.needs_presentation());
            }
            // Polling did not consume the permit or prepare a sudo child.
            assert!(permit.commit());
        }
    }

    #[test]
    fn holding_on_the_ready_tick_requires_a_new_presentation() {
        for cache in [false, true] {
            let mut execution = execution(cache);
            let origin = Instant::now();
            let mut state = OverlayState::new(Scene::Countdown);
            execution.presented(origin, origin).unwrap();
            // Even at the ready boundary, the visibility check must win.
            let permit = state.launch_permit();
            assert!(
                execution
                    .poll(
                        "presentation-fixture",
                        if cache { 3000 } else { 0 },
                        false,
                        &permit
                    )
                    .unwrap()
                    .is_none()
            );
            assert!(!execution.launched());
            assert!(execution.needs_presentation());
            assert!(permit.commit());
            // Time passing and becoming expanded cannot replace the missing notification.
            let permit = state.launch_permit();
            assert!(
                execution
                    .poll("presentation-fixture", 60_000, true, &permit)
                    .unwrap()
                    .is_none()
            );
            assert!(!execution.launched());
            assert!(execution.needs_presentation());
            execution
                .presented(origin + Duration::from_secs(60), origin)
                .unwrap();
            assert!(!execution.needs_presentation());
            assert!(execution.gate.ready(60_000));
            execution.stop(Reason::User);
            assert!(
                execution
                    .presented(origin + Duration::from_secs(61), origin)
                    .is_err()
            );
        }
    }

    #[test]
    fn delayed_first_presentation_starts_a_full_countdown_on_receipt() {
        let mut execution = execution(true);
        let origin = Instant::now();
        execution
            .presented(origin + Duration::from_secs(60), origin)
            .unwrap();
        assert_eq!(execution.gate.remaining_ms(60_000), 3000);
        assert!(!execution.gate.ready(62_999));
        assert!(execution.gate.ready(63_000));
        assert!(
            execution
                .presented(origin + Duration::from_secs(61), origin)
                .is_err()
        );
        assert_eq!(execution.gate.remaining_ms(61_000), 2000);
    }
}
