use super::*;
use crate::execution::Report;
use keyveil_daemon::lease::Event as Lease;

type Local = RequestCoordinator<Report>;

fn reviewing(now: Instant) -> Local {
    let mut request = Local::new(Route::Local, now + Duration::from_secs(120));
    assert_eq!(
        request.step(now, Event::Lease(Lease::Granted)),
        [Effect::BindLocal]
    );
    assert_eq!(
        request.step(now, Event::Bound(Ok(()))),
        [Effect::Ui(UiEffect::Open)]
    );
    request
}

fn visible(generation: u64) -> Event<Report> {
    Event::Ui(UiEvent::Visibility {
        generation,
        held: false,
    })
}

fn presented(generation: u64, now: Instant) -> Event<Report> {
    Event::Ui(UiEvent::Presented {
        generation,
        received_at: now,
    })
}

fn preparing(request: &mut Local, now: Instant) -> Attempt {
    assert_eq!(
        request.step(now, visible(1)),
        [Effect::Ui(UiEffect::RequestFrame(1))]
    );
    assert_eq!(
        request.step(now, presented(1, now)),
        [Effect::ArmLocal {
            generation: 1,
            received_at: now
        }]
    );
    let effects = request.step(now, Event::LocalReady(1));
    let [Effect::PrepareLocal(attempt)] = effects.as_slice() else {
        panic!("expected a single preparation, got {effects:?}");
    };
    *attempt
}

#[test]
fn cancellation_wins_over_late_preparation_and_waits_for_the_ui_before_release() {
    let now = Instant::now();
    let mut request = reviewing(now);
    let attempt = preparing(&mut request, now);
    let cancel = request.step(now, Event::Withdrawn);
    assert!(cancel.contains(&Effect::Interrupt(Reason::User)));
    assert!(cancel.contains(&Effect::Ui(UiEffect::Close)));
    assert!(
        request
            .step(now, Event::Prepared(attempt, Ok(())))
            .is_empty()
    );
    assert!(
        request
            .step(now, Event::Lease(Lease::Checked(attempt.check)))
            .is_empty()
    );
    let report = Report::interrupted(Reason::User, true);
    assert!(request.step(now, Event::Settled(report)).is_empty());
    assert!(request.result().is_none());
    assert_eq!(
        request.step(now, Event::Ui(UiEvent::Exited)),
        [Effect::EndLease(SudoEnd::Release)]
    );
    assert!(request.step(now, Event::Ui(UiEvent::Exited)).is_empty());
    request.step(now, Event::LeaseEnded(lease::EndResult::Released));
    assert_eq!(request.result().unwrap().reason, Some(Reason::User));
}

pub(crate) fn committed(now: Instant) -> Local {
    let mut request = reviewing(now);
    let a = preparing(&mut request, now);
    assert_eq!(
        request.step(now, Event::Prepared(a, Ok(()))),
        [Effect::CheckLease(a.check)]
    );
    assert_eq!(
        request.step(now, Event::Lease(Lease::Checked(a.check))),
        [Effect::TryCommit(a)]
    );
    assert_eq!(
        request.step(now, Event::CommitDecided(a, Commit::Won)),
        [Effect::StartCommitted(a)]
    );
    assert!(
        request
            .step(now, Event::CommitDecided(a, Commit::Won))
            .is_empty()
    );
    request
}

#[test]
fn a_local_close_interrupts_before_the_animation_then_waits_for_loop_exit() {
    let now = Instant::now();
    let mut request = committed(now);
    assert_eq!(
        request.step(now, Event::Ui(UiEvent::CancelRequested)),
        [Effect::Interrupt(Reason::User)]
    );
    assert!(
        request
            .step(
                now,
                Event::Settled(Report::interrupted(Reason::User, false))
            )
            .is_empty()
    );
    assert_eq!(
        request.step(now, Event::Ui(UiEvent::Dismissed)),
        [Effect::Ui(UiEffect::Close)]
    );
    assert_eq!(
        request.step(now, Event::Ui(UiEvent::Exited)),
        [Effect::EndLease(SudoEnd::Disconnect)]
    );
    request.step(now, Event::LeaseEnded(lease::EndResult::Disconnected));
    assert!(!request.result().unwrap().stopped);
}

#[test]
fn a_hold_drains_preparation_or_check_then_requires_a_new_visible_frame() {
    for after_prepare in [false, true] {
        let now = Instant::now();
        let mut request = reviewing(now);
        let a = preparing(&mut request, now);
        if after_prepare {
            request.step(now, Event::Prepared(a, Ok(())));
        }
        let held = Event::Ui(UiEvent::Visibility {
            generation: 2,
            held: true,
        });
        assert_eq!(request.step(now, held), [Effect::PauseLocal]);
        assert!(request.step(now, visible(3)).is_empty());
        assert!(request.step(now, presented(1, now)).is_empty());
        let late = if after_prepare {
            Event::Lease(Lease::Checked(a.check))
        } else {
            Event::Prepared(a, Ok(()))
        };
        assert_eq!(request.step(now, late), [Effect::SuspendLocal(a)]);
        assert!(request.step(now, late).is_empty());
        assert_eq!(
            request.step(now, Event::Suspended(a, Ok(()))),
            [Effect::Ui(UiEffect::RequestFrame(3))]
        );
        assert!(request.step(now, Event::LocalReady(3)).is_empty());
        assert!(request.step(now, presented(1, now)).is_empty());
        request.step(now, presented(3, now));
        let start = request.step(now, Event::LocalReady(3));
        let [Effect::PrepareLocal(b)] = start.as_slice() else {
            panic!("{start:?}")
        };
        assert_ne!(a.check, b.check);
        request.step(now, Event::Prepared(*b, Ok(())));
        assert!(
            request
                .step(now, Event::Lease(Lease::Checked(a.check)))
                .is_empty()
        );
        assert_eq!(
            request.step(now, Event::Lease(Lease::Checked(b.check))),
            [Effect::TryCommit(*b)]
        );
    }
}

#[test]
fn early_ui_exit_and_lost_lease_do_not_override_a_complete_result() {
    let now = Instant::now();
    let mut request = committed(now);
    assert_eq!(
        request.step(now, Event::Ui(UiEvent::Exited)),
        [Effect::Interrupt(Reason::UiDisconnected)]
    );
    assert!(
        request
            .step(now, Event::Lease(Lease::Lost(Loss::Transport)))
            .is_empty()
    );
    let result = Report {
        result: keyveil_core::Outcome::Success,
        code: Some(0),
        reason: None,
        stopped: true,
    };
    assert_eq!(
        request.step(now, Event::Settled(result)),
        [Effect::EndLease(SudoEnd::Release)]
    );
    request.step(now, Event::LeaseEnded(lease::EndResult::Unconfirmed));
    assert_eq!(request.result().unwrap().code, Some(0));
}

#[test]
fn a_grant_after_withdrawal_never_opens_the_ui() {
    let now = Instant::now();
    let mut request = Local::new(Route::Local, now + Duration::from_secs(3));
    assert_eq!(
        request.step(now, Event::Withdrawn),
        [Effect::Interrupt(Reason::User)]
    );
    assert!(request.step(now, Event::Lease(Lease::Granted)).is_empty());
    assert_eq!(
        request.step(now, Event::Settled(Report::interrupted(Reason::User, true))),
        [Effect::EndLease(SudoEnd::Disconnect)]
    );
}

#[test]
fn an_expired_attempt_cannot_consume_the_permit() {
    let now = Instant::now();
    let mut request = reviewing(now);
    let a = preparing(&mut request, now);
    request.step(now, Event::Prepared(a, Ok(())));
    let expired = now + Duration::from_secs(120);
    assert_eq!(
        request.step(expired, Event::Lease(Lease::Checked(a.check))),
        [
            Effect::Ui(UiEffect::Close),
            Effect::Interrupt(Reason::Deadline),
        ]
    );
    assert!(
        request
            .step(expired, Event::CommitDecided(a, Commit::Won))
            .is_empty()
    );
}

fn report(result: keyveil_core::Outcome) -> Report {
    Report {
        result,
        code: Some(if result == keyveil_core::Outcome::Success {
            0
        } else {
            1
        }),
        reason: None,
        stopped: true,
    }
}

#[test]
fn short_commands_get_a_running_phase_timed_from_the_first_frame() {
    use keyveil_core::Outcome;
    for outcome in [Outcome::Success, Outcome::Failed] {
        let now = Instant::now();
        let mut request = committed(now);
        let report = report(outcome);
        assert_eq!(
            request.step(now, Event::Settled(report)),
            [Effect::Ui(UiEffect::ShowRunning)]
        );
        let frame = now + Duration::from_millis(400);
        request.step(frame, Event::Ui(UiEvent::RunningPresented(frame)));
        assert!(
            request
                .step(frame + Duration::from_millis(299), Event::Tick)
                .is_empty()
        );
        assert_eq!(
            request.step(frame + Duration::from_millis(300), Event::Tick),
            [Effect::Ui(UiEffect::ShowResult(
                report.result_view().unwrap()
            ))]
        );
        assert!(
            request
                .step(frame + Duration::from_secs(1), Event::Tick)
                .is_empty()
        );
    }
}

#[test]
fn missing_frame_feedback_does_not_block_the_result() {
    let now = Instant::now();
    let mut request = committed(now);
    let result = report(keyveil_core::Outcome::Success);
    request.step(now, Event::Settled(result));
    assert!(
        request
            .step(now + Duration::from_millis(999), Event::Tick)
            .is_empty()
    );
    let deadline = now + Duration::from_secs(1);
    assert_eq!(
        request.step(deadline, Event::Tick),
        [Effect::Ui(UiEffect::ShowResult(
            result.result_view().unwrap()
        ))]
    );
    assert!(
        request
            .step(deadline, Event::Ui(UiEvent::RunningPresented(deadline)))
            .is_empty()
    );
    assert!(
        request
            .step(deadline + Duration::from_secs(1), Event::Tick)
            .is_empty()
    );
}

#[test]
fn observed_running_does_not_delay_an_already_visible_phase() {
    let now = Instant::now();
    let mut request = committed(now);
    let result = report(keyveil_core::Outcome::Failed);
    assert_eq!(
        request.step(now, Event::RunningObserved),
        [Effect::Ui(UiEffect::ShowRunning)]
    );
    request.step(now, Event::Ui(UiEvent::RunningPresented(now)));
    assert!(request.step(now, Event::RunningObserved).is_empty());
    assert_eq!(
        request.step(now + Duration::from_secs(1), Event::Settled(result)),
        [Effect::Ui(UiEffect::ShowResult(
            result.result_view().unwrap()
        ))]
    );
}

#[test]
fn authentication_rejection_does_not_claim_execution_started() {
    let now = Instant::now();
    let mut request = committed(now);
    let mut rejection = report(keyveil_core::Outcome::Failed);
    rejection.reason = Some(Reason::AuthenticationRejected);
    assert_eq!(
        request.step(now, Event::Settled(rejection)),
        [Effect::Ui(UiEffect::ShowResult(ResultView {
            outcome: keyveil_core::Outcome::Failed,
            code: Some(1),
            authentication_rejected: true,
        }))]
    );
}

#[test]
fn successful_sudo_keeps_the_display_until_the_completion_animation_finishes() {
    use keyveil_overlay::{OverlayState, Scene, ui};
    let now = Instant::now();
    let mut request = committed(now);
    let result = report(keyveil_core::Outcome::Success);
    request.step(now, Event::Settled(result));
    let shown = now + Duration::from_secs(1);
    let mut state = OverlayState::new(Scene::Running);
    state.theme.animation = true;
    state.tick(10.);
    let effects = request.step(shown, Event::Tick);
    let [Effect::Ui(UiEffect::ShowResult(view))] = effects.as_slice() else {
        panic!("expected a visible result")
    };
    view.display(&mut state);
    for time in [20., 20.5, 21.27, 21.49] {
        state.tick(time);
        assert!(!ui::finished(&state));
        assert!(request.step(shown, Event::Tick).is_empty());
        assert!(request.result().is_none());
    }
    state.tick(21.5);
    assert!(ui::finished(&state));
    assert_eq!(
        request.step(shown, Event::Ui(UiEvent::Dismissed)),
        [Effect::Ui(UiEffect::Close)]
    );
    assert!(
        request
            .step(shown, Event::Lease(Lease::Lost(Loss::Revoked)))
            .is_empty()
    );
    assert_eq!(
        request.step(shown, Event::Ui(UiEvent::Exited)),
        [Effect::EndLease(SudoEnd::Release)]
    );
    request.step(shown, Event::LeaseEnded(lease::EndResult::Unconfirmed));
    let completed = request.result().unwrap();
    assert_eq!(completed.result, keyveil_core::Outcome::Success);
    assert_eq!(completed.code, Some(0));
    assert_eq!(completed.reason, None);
}

#[test]
fn closing_a_completed_request_keeps_its_result_while_animating() {
    let now = Instant::now();
    let mut request = committed(now);
    request.step(now, Event::Settled(report(keyveil_core::Outcome::Success)));
    assert!(
        request
            .step(now, Event::Ui(UiEvent::CancelRequested))
            .is_empty()
    );
    assert!(
        request
            .step(
                now,
                Event::Settled(Report::interrupted(Reason::User, false))
            )
            .is_empty()
    );
    assert_eq!(
        request.step(now, Event::Ui(UiEvent::Dismissed)),
        [Effect::Ui(UiEffect::Close)]
    );
    assert_eq!(
        request.step(now, Event::Ui(UiEvent::Exited)),
        [Effect::EndLease(SudoEnd::Release)]
    );
    request.step(now, Event::LeaseEnded(lease::EndResult::Released));
    assert_eq!(request.result().unwrap().code, Some(0));
}

#[test]
fn failed_ui_transport_during_dismissal_quits_without_waiting_for_the_deadline() {
    let now = Instant::now();
    let mut request = committed(now);
    request.step(now, Event::Ui(UiEvent::CancelRequested));
    request.step(now, Event::Settled(Report::interrupted(Reason::User, true)));
    assert_eq!(
        request.step(now, Event::ExecutionFailed(Reason::UiDisconnected)),
        [Effect::Ui(UiEffect::Close)]
    );
    assert_eq!(
        request.step(now, Event::Ui(UiEvent::Exited)),
        [Effect::EndLease(SudoEnd::Release)]
    );
}

#[test]
fn ssh_requires_an_explicit_approval_after_a_frame_and_a_fresh_lease_check() {
    let now = Instant::now();
    for early in [false, true] {
        let mut request = Local::new(Route::Ssh, now + Duration::from_secs(120));
        assert_eq!(
            request.step(now, Event::Lease(Lease::Granted)),
            [Effect::Ui(UiEffect::Open)]
        );
        request.step(now, visible(1));
        if early {
            assert!(
                request
                    .step(now, Event::Ui(UiEvent::Approved(1)))
                    .contains(&Effect::Interrupt(Reason::Rejected))
            );
            assert!(request.step(now, presented(1, now)).is_empty());
            continue;
        }
        assert!(request.step(now, presented(1, now)).is_empty());
        let approval = request.step(now, Event::Ui(UiEvent::Approved(1)));
        let [Effect::CheckLease(check)] = approval.as_slice() else {
            panic!("{approval:?}")
        };
        assert_eq!(
            request.step(now, Event::Lease(Lease::Focus)),
            [Effect::Ui(UiEffect::Focus)]
        );
        assert!(
            request
                .step(now, Event::Ui(UiEvent::Approved(1)))
                .is_empty()
        );
        assert!(
            request
                .step(now, visible(3))
                .contains(&Effect::Interrupt(Reason::Rejected))
        );
        assert!(
            request
                .step(now, Event::Lease(Lease::Checked(*check)))
                .is_empty()
        );
    }
}

#[test]
fn feedback_after_the_fallback_deadline_cannot_restart_the_wait() {
    let now = Instant::now();
    let mut request = committed(now);
    let report = report(keyveil_core::Outcome::Success);
    request.step(now, Event::Settled(report));
    // The owner received no Tick at exactly one second.
    let late = now + Duration::from_millis(1001);
    assert_eq!(
        request.step(late, Event::Ui(UiEvent::RunningPresented(late))),
        [Effect::Ui(UiEffect::ShowResult(
            report.result_view().unwrap()
        ))]
    );
    assert!(
        request
            .step(late + Duration::from_secs(1), Event::Tick)
            .is_empty()
    );
}

#[test]
fn a_real_frame_before_fallback_gets_its_full_minimum_duration() {
    let now = Instant::now();
    let mut request = committed(now);
    let report = report(keyveil_core::Outcome::Failed);
    request.step(now, Event::Settled(report));
    let frame = now + Duration::from_millis(999);
    assert!(
        request
            .step(frame, Event::Ui(UiEvent::RunningPresented(frame)))
            .is_empty()
    );
    assert!(
        request
            .step(now + Duration::from_secs(1), Event::Tick)
            .is_empty()
    );
    assert_eq!(
        request.step(frame + Duration::from_millis(300), Event::Tick),
        [Effect::Ui(UiEffect::ShowResult(
            report.result_view().unwrap()
        ))]
    );
}

#[test]
fn a_revoked_permit_cannot_rearm_from_a_delayed_frame_of_the_same_generation() {
    let now = Instant::now();
    let mut request = reviewing(now);
    let attempt = preparing(&mut request, now);
    request.step(now, Event::Prepared(attempt, Ok(())));
    request.step(now, Event::Lease(Lease::Checked(attempt.check)));
    // The UI has invalidated the permit, but its next snapshot is still in flight.
    assert_eq!(
        request.step(now, Event::CommitDecided(attempt, Commit::Invalidated)),
        [Effect::PauseLocal, Effect::SuspendLocal(attempt)]
    );
    assert!(
        request
            .step(now, Event::Suspended(attempt, Ok(())))
            .is_empty()
    );
    assert!(request.step(now, visible(1)).is_empty());
    assert!(request.step(now, presented(1, now)).is_empty());
    assert!(request.step(now, Event::LocalReady(1)).is_empty());
    assert_eq!(
        request.step(now, visible(3)),
        [Effect::Ui(UiEffect::RequestFrame(3))]
    );
    assert_eq!(
        request.step(now, presented(3, now)),
        [Effect::ArmLocal {
            generation: 3,
            received_at: now
        }]
    );
}
