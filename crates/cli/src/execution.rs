//! One owner serializes presentation, startup, completion and cancellation.
mod lifecycle;
use crate::sudo::Sudo;
use keyveil_agent::{ExecutionState, Invocation, LaunchGate};
use keyveil_core::Outcome;
use keyveil_history::Reason;
use keyveil_overlay::{OverlayState, Scene};
pub use lifecycle::Report;
use lifecycle::commit_launch;
#[cfg(test)]
use std::process::ExitStatus;
use std::time::Instant;

impl Report {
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
    pub(crate) control: Option<std::sync::Arc<std::os::unix::net::UnixStream>>,
    binding: Option<crate::session::Binding>,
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
            control: None,
            binding: None,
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
    pub fn withdrawn(&self) -> bool {
        self.control.as_deref().is_some_and(crate::mcp::withdrawn)
    }
    pub fn bind(&mut self, id: &str, deadline: u64) -> std::io::Result<()> {
        if self.binding.is_some() || self.origin.is_some() {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        let binding = crate::session::Binding::capture(&self.invocation, id, self.cache, deadline)?;
        binding.verify_peer(std::process::id() as i32)?;
        self.binding = Some(binding);
        Ok(())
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
        check_lease: impl FnOnce() -> Result<(), Reason>,
    ) -> Result<Option<Report>, Reason> {
        if !expanded {
            self.hold(elapsed);
        }
        if self.gate.ready(elapsed) {
            let binding = self.binding.as_ref().ok_or(Reason::Unavailable)?;
            if crate::now_ms() >= binding.deadline {
                return Err(Reason::Deadline);
            }
            binding
                .matches(&self.invocation, id, self.cache, binding.deadline)
                .map_err(|_| Reason::Unavailable)?;
            let child = Sudo::prepare(&self.invocation, self.cache, id, binding)
                .map_err(|_| Reason::Unavailable)?;
            // Preparation can outlive the grant checked before the UI reply.
            if let Err(reason) = check_lease() {
                child.abandon();
                return Err(reason);
            }
            if self.withdrawn() {
                child.abandon();
                return Err(Reason::User);
            }
            match commit_launch(
                &mut self.gate,
                elapsed,
                crate::now_ms(),
                binding.deadline,
                || permit.commit(),
            ) {
                Ok(true) => (),
                Ok(false) => {
                    child.hold().map_err(|_| Reason::Unavailable)?;
                    return Ok(None);
                }
                Err(reason) => {
                    child.abandon();
                    return Err(reason);
                }
            }
            // Retain the service even if the spawn acknowledgement is lost.
            self.child
                .insert(child)
                .launch()
                .map_err(|_| Reason::SessionLost)?;
        }
        self.poll_child()
    }
    pub fn poll_child(&mut self) -> Result<Option<Report>, Reason> {
        let Some(child) = self.child.as_mut() else {
            return Ok(None);
        };
        if self.gate.execution() == ExecutionState::LaunchRequested && child.started() {
            self.gate
                .observe_execution_started()
                .map_err(|_| Reason::Unavailable)?;
        }
        self.receive_exit()
    }
    fn receive_exit(&mut self) -> Result<Option<Report>, Reason> {
        let Some(child) = self.child.as_mut() else {
            return Ok(None);
        };
        let Some(status) = child.try_wait().map_err(|_| Reason::SessionLost)? else {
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
        // A final status may already be queued when the lease or UI goes away.
        // Only a complete status received before cancellation can settle the result.
        let session_lost = match self.receive_exit() {
            Ok(Some(report)) => return report,
            Ok(None) => false,
            Err(_) => true,
        };
        let result_unknown = self.child.as_ref().is_some_and(|child| {
            session_lost
                || child.has_partial_exit()
                || !matches!(reason, Reason::User | Reason::Deadline)
        });
        self.gate.cancel();
        let local_stopped = self.child.as_mut().is_none_or(Sudo::cancel);
        let confirmed = self.stop_confirmed(self.launched(), local_stopped);
        if self.child.is_some() {
            let _ = self.gate.observe_stopped(confirmed);
        }
        let mut report = Report::interrupted(reason, confirmed);
        // An empty cgroup confirms cleanup, not the outcome before a lost reply.
        if result_unknown {
            report.result = Outcome::Unknown;
        }
        report
    }
}
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    fn launch_requested(
        root: &std::path::Path,
        plugin: bool,
        acknowledged: bool,
    ) -> (Execution, std::os::unix::net::UnixStream) {
        use std::io::{Read, Write};
        let group = root.join("group");
        let (mut child, mut peer) = crate::sudo::tests::fixture(&group);
        if acknowledged {
            peer.write_all(b"S").unwrap();
            peer.write_all(&std::process::id().to_ne_bytes()).unwrap();
        } else {
            peer.shutdown(std::net::Shutdown::Write).unwrap();
        }
        assert_eq!(child.launch().is_ok(), acknowledged);
        let mut command = [0];
        peer.read_exact(&mut command).unwrap();
        assert_eq!(&command, b"L");
        let inv = Invocation::parse(
            &["--impact", "change", "--", "/bin/worker"].map(str::to_owned),
            "/".into(),
        )
        .unwrap();
        let mut exec = if plugin {
            Execution::plugin(inv)
        } else {
            Execution::new(inv, false)
        };
        exec.gate.presented(Some(0), 0).unwrap();
        exec.gate.mark_started(0).unwrap();
        exec.child = Some(child);
        std::fs::write(group.join("cgroup.events"), "populated 0\n").unwrap();
        (exec, peer)
    }

    pub(crate) fn launched(
        root: &std::path::Path,
        plugin: bool,
    ) -> (Execution, std::os::unix::net::UnixStream) {
        launch_requested(root, plugin, true)
    }

    fn launched_plugin(root: &std::path::Path) -> (Execution, std::os::unix::net::UnixStream) {
        launched(root, true)
    }

    #[test]
    fn lost_cli_session_preserves_stop_confirmation_but_not_the_result() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut exec, peer) = launched(tmp.path(), false);
        drop(peer);
        let reason = exec.poll_child().unwrap_err();
        let report = exec.stop(reason);
        assert_eq!(report.result, Outcome::Unknown);
        assert_eq!(report.reason, Some(Reason::SessionLost));
        assert_eq!(report.code, None);
        assert!(report.stopped);
    }

    #[test]
    fn unexpected_disconnect_after_launch_has_no_result_even_with_a_live_session() {
        for plugin in [false, true] {
            for reason in [Reason::LeaseLost, Reason::UiDisconnected, Reason::UiTimeout] {
                let tmp = tempfile::tempdir().unwrap();
                let (mut exec, _peer) = launched(tmp.path(), plugin);
                let report = exec.stop(reason);
                assert_eq!(report.result, Outcome::Unknown);
                assert_eq!(report.reason, Some(reason));
                assert_eq!(report.code, None);
                assert_eq!(report.stopped, !plugin);
            }
        }
    }

    #[test]
    fn partial_exit_is_unknown_before_or_after_the_session_disconnects() {
        use std::io::Write;
        for plugin in [false, true] {
            for bytes in 1..4 {
                for disconnected in [false, true] {
                    for reason in [Reason::User, Reason::Deadline, Reason::LeaseLost] {
                        let tmp = tempfile::tempdir().unwrap();
                        let (mut exec, mut peer) = launched(tmp.path(), plugin);
                        peer.write_all(&[0; 3][..bytes]).unwrap();
                        assert!(exec.poll_child().unwrap().is_none());
                        let _peer = (!disconnected).then_some(peer);
                        let report = exec.stop(reason);
                        assert_eq!(report.result, Outcome::Unknown);
                        assert_eq!(report.reason, Some(reason));
                        assert_eq!(report.code, None);
                        assert_eq!(report.stopped, !plugin);
                    }
                }
            }
        }
    }

    #[test]
    fn lost_launch_acknowledgement_cannot_confirm_a_result() {
        for plugin in [false, true] {
            for reason in [Reason::SessionLost, Reason::User, Reason::Deadline] {
                let tmp = tempfile::tempdir().unwrap();
                let (mut exec, _peer) = launch_requested(tmp.path(), plugin, false);
                let report = exec.stop(reason);
                assert_eq!(report.result, Outcome::Unknown);
                assert_eq!(report.reason, Some(reason));
                assert_eq!(report.code, None);
                assert_eq!(report.stopped, !plugin);
                assert!(!tmp.path().join("request.permit").exists());
            }
        }
    }

    #[test]
    fn healthy_cli_session_preserves_explicit_cancellation_and_expiry() {
        for (reason, result, status) in [
            (Reason::User, Outcome::Cancelled, 130),
            (Reason::Deadline, Outcome::Expired, 124),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let (mut exec, _peer) = launched(tmp.path(), false);
            let report = exec.stop(reason);
            assert_eq!(report.result, result);
            assert_eq!(report.reason, Some(reason));
            assert_eq!(report.status(), status);
            assert!(report.stopped);
        }
    }

    #[test]
    fn interruption_before_launch_preserves_the_known_result() {
        let inv = Invocation::parse(
            &["--impact", "change", "--", "/bin/worker"].map(str::to_owned),
            "/".into(),
        )
        .unwrap();
        for plugin in [false, true] {
            for (reason, result) in [
                (Reason::User, Outcome::Cancelled),
                (Reason::Deadline, Outcome::Expired),
                (Reason::LeaseLost, Outcome::Disconnected),
                (Reason::UiDisconnected, Outcome::Failed),
                (Reason::SessionLost, Outcome::Failed),
            ] {
                let mut exec = if plugin {
                    Execution::plugin(inv.clone())
                } else {
                    Execution::new(inv.clone(), false)
                };
                let report = exec.stop(reason);
                assert_eq!(report.result, result);
                assert_eq!(report.reason, Some(reason));
                assert!(report.stopped);
            }
        }
    }

    #[test]
    fn delivered_exit_survives_lease_loss_before_the_next_poll() {
        use std::io::Write;
        for (plugin, code) in [(false, 0_i32), (false, 7), (true, 0), (true, 7)] {
            let tmp = tempfile::tempdir().unwrap();
            let (mut exec, mut peer) = launched(tmp.path(), plugin);
            peer.write_all(&(code << 8).to_ne_bytes()).unwrap();
            drop(peer);
            let report = exec.stop(Reason::LeaseLost);
            assert_eq!(report.code, Some(code));
            assert_eq!(report.status(), code as u8);
            assert_eq!(report.reason, None);
            assert!(report.stopped);
        }
    }

    #[test]
    fn a_partial_exit_does_not_confirm_success_on_disconnect() {
        use std::io::Write;
        let tmp = tempfile::tempdir().unwrap();
        let (mut exec, mut peer) = launched_plugin(tmp.path());
        peer.write_all(&[0; 3]).unwrap();
        assert!(exec.poll_child().unwrap().is_none());
        drop(peer);
        let report = exec.stop(Reason::LeaseLost);
        assert_eq!(report.result, Outcome::Unknown);
        assert_eq!(report.code, None);
        assert!(!tmp.path().join("request.permit").exists());
    }

    #[test]
    fn plugin_exit_during_a_ui_delay_retains_the_status() {
        use std::io::Write;
        let tmp = tempfile::tempdir().unwrap();
        let (mut exec, mut peer) = launched_plugin(tmp.path());
        peer.write_all(&(7_i32 << 8).to_ne_bytes()).unwrap();
        let report = exec.poll_child().unwrap().unwrap();
        assert_eq!(report.result, Outcome::Failed);
        assert_eq!(report.code, Some(7));
        assert_eq!(report.reason, None);
    }

    #[test]
    fn lost_session_after_plugin_launch_has_no_exit_code() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut exec, peer) = launched_plugin(tmp.path());
        drop(peer);
        let reason = exec.poll_child().unwrap_err();
        let report = exec.stop(reason);
        assert_eq!(report.result, Outcome::Unknown);
        assert_eq!(report.code, None);
        assert_eq!(serde_json::to_value(report.reason).unwrap(), "session-lost");
    }

    #[test]
    fn interruption_during_a_ui_delay_revokes_the_plugin_grant() {
        use std::io::Read;
        for reason in [
            Reason::User,
            Reason::LeaseLost,
            Reason::Deadline,
            Reason::UiDisconnected,
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let (mut exec, mut peer) = launched_plugin(tmp.path());
            peer.set_nonblocking(true).unwrap();
            let report = exec.stop(reason);
            assert_eq!(report.result, Outcome::Unknown);
            assert_eq!(report.reason, Some(reason));
            assert!(!tmp.path().join("request.permit").exists());
            assert_eq!(peer.read(&mut [0]).unwrap(), 0);
        }
    }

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
                        .poll(
                            "presentation-fixture",
                            elapsed,
                            true,
                            &permit,
                            || unreachable!()
                        )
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
                        &permit,
                        || unreachable!()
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
                    .poll(
                        "presentation-fixture",
                        60_000,
                        true,
                        &permit,
                        || unreachable!()
                    )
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
