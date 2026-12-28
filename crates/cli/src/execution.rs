//! One owner serializes presentation, startup, completion and cancellation.
mod lifecycle;
mod preparation;
#[cfg(test)]
mod preparation_tests;
use crate::sudo::{Completion, Sudo};
use keyveil_agent::{ExecutionState, Invocation, LaunchGate};
use keyveil_core::Outcome;
use keyveil_history::Reason;
#[cfg(test)]
use keyveil_overlay::{OverlayState, Scene};
pub use lifecycle::Report;
use lifecycle::commit_launch;
use preparation::{Preparation, Startup};
#[cfg(test)]
use std::process::ExitStatus;
use std::time::Instant;

pub struct Execution {
    invocation: Invocation,
    cache: bool,
    may_delegate: bool,
    gate: LaunchGate,
    pub(crate) control: Option<std::sync::Arc<std::os::unix::net::UnixStream>>,
    binding: Option<std::sync::Arc<crate::session::Binding>>,
    startup: Startup,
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
            startup: Startup::Idle,
            child: None,
            origin: None,
        }
    }
    pub fn plugin(invocation: Invocation) -> Self {
        let mut execution = Self::new(invocation, false);
        execution.may_delegate = true;
        execution
    }
    pub fn withdrawn(&self) -> bool {
        self.control.as_deref().is_some_and(crate::mcp::withdrawn)
    }
    pub fn request(&self) -> (Invocation, bool) {
        (self.invocation.clone(), self.cache)
    }
    pub fn bind(&mut self, id: &str, deadline: u64) -> std::io::Result<()> {
        if self.binding.is_some() || self.origin.is_some() {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        let binding = crate::session::Binding::capture(&self.invocation, id, self.cache, deadline)?;
        binding.verify_peer(std::process::id() as i32)?;
        self.binding = Some(std::sync::Arc::new(binding));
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
    pub fn hold(&mut self, elapsed: u64) {
        self.gate.hold(elapsed);
    }
    pub fn launched(&self) -> bool {
        self.child.is_some()
    }
    #[cfg(test)]
    pub fn needs_presentation(&self) -> bool {
        self.gate.needs_presentation()
    }
    pub fn running(&self) -> bool {
        self.gate.execution() == ExecutionState::Running
    }
    pub fn ready(&self, elapsed: u64) -> bool {
        self.gate.ready(elapsed) && matches!(self.startup, Startup::Idle) && self.child.is_none()
    }
    pub fn prepare(&mut self, id: &str, elapsed: u64, generation: u64) -> Result<(), Reason> {
        if !self.ready(elapsed) {
            return Err(Reason::Unavailable);
        }
        let binding = self.binding.as_ref().ok_or(Reason::Unavailable)?;
        if crate::now_ms() >= binding.deadline {
            return Err(Reason::Deadline);
        }
        if self.withdrawn() {
            return Err(Reason::User);
        }
        binding
            .matches(&self.invocation, id, self.cache, binding.deadline)
            .map_err(|_| Reason::Unavailable)?;
        let (invocation, cache, id, binding) = (
            self.invocation.clone(),
            self.cache,
            id.to_owned(),
            std::sync::Arc::clone(binding),
        );
        self.startup = Startup::Preparing(Preparation::start(move || {
            Sudo::prepare(&invocation, cache, &id, &binding, generation)
                .map_err(|_| Reason::Unavailable)
        })?);
        Ok(())
    }
    pub fn poll_prepared(&mut self) -> Option<Result<(), Reason>> {
        let Startup::Preparing(preparation) = &self.startup else {
            return None;
        };
        if !preparation.finished() {
            return None;
        }
        let Startup::Preparing(mut preparation) =
            std::mem::replace(&mut self.startup, Startup::Idle)
        else {
            unreachable!()
        };
        Some(preparation.take().map(|child| {
            self.startup = Startup::Prepared(child);
        }))
    }
    pub fn suspend(&mut self) -> Result<(), Reason> {
        if !matches!(self.startup, Startup::Prepared(_)) {
            return Err(Reason::Unavailable);
        }
        let Startup::Prepared(child) = std::mem::replace(&mut self.startup, Startup::Idle) else {
            unreachable!()
        };
        child.hold().map_err(|_| Reason::Unavailable)
    }
    pub fn commit(
        &mut self,
        elapsed: u64,
        authorize: impl FnOnce(&Sudo) -> std::io::Result<bool>,
    ) -> Result<bool, Reason> {
        let Startup::Prepared(terminal) = &self.startup else {
            return Err(Reason::Unavailable);
        };
        if self.withdrawn() {
            return Err(Reason::User);
        }
        let binding = self.binding.as_ref().ok_or(Reason::Unavailable)?;
        let mut disconnected = false;
        let committed = commit_launch(
            &mut self.gate,
            elapsed,
            crate::now_ms(),
            binding.deadline,
            || {
                authorize(terminal).unwrap_or_else(|_| {
                    disconnected = true;
                    false
                })
            },
        )?;
        if disconnected {
            return Err(Reason::UiDisconnected);
        }
        if committed {
            let Startup::Prepared(child) = std::mem::replace(&mut self.startup, Startup::Idle)
            else {
                unreachable!()
            };
            self.startup = Startup::Committed(child);
        }
        Ok(committed)
    }
    pub fn record_frame(
        &self,
        approver: &keyveil_daemon::lease::Approver,
        generation: u64,
    ) -> Result<(), Reason> {
        let binding = self.binding.as_ref().ok_or(Reason::Unavailable)?;
        let frame = keyveil_daemon::Presentation {
            generation,
            digest: binding.digest,
            cache: self.cache,
        };
        approver
            .frame(Some(frame))
            .then_some(())
            .ok_or(Reason::LeaseLost)
    }

    pub fn approve(
        &self,
        approver: &keyveil_daemon::lease::Approver,
        id: &str,
        generation: u64,
    ) -> Result<(), Reason> {
        let Startup::Committed(child) = &self.startup else {
            return Err(Reason::Unavailable);
        };
        let binding = self.binding.as_ref().ok_or(Reason::Unavailable)?;
        if self.withdrawn() {
            return Err(Reason::User);
        }
        let launch = keyveil_daemon::Launch {
            id: id.into(),
            cache: self.cache,
            deadline_ms: binding.deadline,
            digest: binding.digest,
            generation,
            presenter: std::process::id() as i32,
            terminal: child.service_pid().map_err(|_| Reason::SessionLost)?,
            sid: rustix::process::getsid(None)
                .map_err(|_| Reason::Unavailable)?
                .as_raw_nonzero()
                .get(),
        };
        if !approver.approve(launch) {
            return Err(Reason::LeaseLost);
        }
        if self.withdrawn() {
            return Err(Reason::User);
        }
        if crate::now_ms() >= binding.deadline {
            return Err(Reason::Deadline);
        }
        Ok(())
    }
    pub fn launch(&mut self) -> Result<(), Reason> {
        if !matches!(self.startup, Startup::Committed(_)) || self.child.is_some() {
            return Err(Reason::Unavailable);
        }
        let Startup::Committed(child) = std::mem::replace(&mut self.startup, Startup::Idle) else {
            unreachable!()
        };
        // Keep ownership even if the acknowledgement is missing after sending L.
        self.child
            .insert(child)
            .launch()
            .map_err(|_| Reason::SessionLost)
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
        let status = match child.try_wait().map_err(|_| Reason::SessionLost)? {
            None => return Ok(None),
            Some(Completion::Exited(status)) => status,
            Some(Completion::CancelledPrompt) => {
                // The verified AskPass request was still waiting for input.
                // No application could have been started by this sudo yet.
                let pending = self.gate.execution() == ExecutionState::LaunchRequested;
                self.gate.cancel();
                let stopped = child.cancel() && pending;
                let _ = self.gate.observe_stopped(stopped);
                self.child.take();
                return Ok(Some(Report::interrupted(Reason::User, stopped)));
            }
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
        self.abandon_preparation();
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
    fn abandon_preparation(&mut self) {
        match std::mem::replace(&mut self.startup, Startup::Idle) {
            Startup::Prepared(child) | Startup::Committed(child) => child.abandon(),
            // Preparation's Drop joins and abandons a late successful result.
            Startup::Preparing(preparation) => drop(preparation),
            Startup::Idle => (),
        }
    }
}
impl Drop for Execution {
    fn drop(&mut self) {
        self.abandon_preparation();
    }
}
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::request::Resolution;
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
    fn cancelling_a_verified_password_prompt_is_not_a_lost_session() {
        use std::io::Write;
        for plugin in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let (mut exec, mut peer) = launched(tmp.path(), plugin);
            peer.write_all(b"CANC").unwrap();
            drop(peer);
            let report = exec.poll_child().unwrap().unwrap();
            assert_eq!(report.result, Outcome::Cancelled);
            assert_eq!(report.reason, Some(Reason::User));
            assert_eq!(report.code, None);
            assert!(report.stopped);
        }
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
        report.result_view().unwrap().display(&mut state);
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
        report.result_view().unwrap().display(&mut state);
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
    fn preparation_without_presentation_never_attempts_startup() {
        for cache in [false, true] {
            let mut execution = execution(cache);
            let mut state = OverlayState::new(Scene::Agent);
            let permit = state.launch_permit();
            for elapsed in [0, 500, 5000, 120_000] {
                assert!(!execution.ready(elapsed));
                assert_eq!(
                    execution.prepare("presentation-fixture", elapsed, 0),
                    Err(Reason::Unavailable)
                );
                assert!(!execution.launched());
                assert!(execution.needs_presentation());
            }
            // Rejected preparation did not consume the permit or create a child.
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
            let elapsed = if cache { 3000 } else { 0 };
            execution.hold(elapsed);
            assert!(!execution.ready(elapsed));
            assert_eq!(
                execution.prepare("presentation-fixture", elapsed, 0),
                Err(Reason::Unavailable)
            );
            assert!(!execution.launched());
            assert!(execution.needs_presentation());
            // Time passing and becoming expanded cannot replace the missing notification.
            assert!(!execution.ready(60_000));
            assert_eq!(
                execution.prepare("presentation-fixture", 60_000, 0),
                Err(Reason::Unavailable)
            );
            assert!(permit.commit());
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
