//! Drive the production gate and report classification with synthetic observations.
use super::*;
use keyveil_agent::AuthenticationState;
use std::os::unix::process::ExitStatusExt;

fn trace(cache: bool, events: &[u8]) {
    let mut gate = LaunchGate::new(cache);
    let mut visible = false;
    let mut cancelled = false;
    let mut launched = false;
    let mut running = false;
    let mut visible_ms = 0;
    for (i, event) in events.iter().enumerate() {
        let now = i as u64 * 1000;
        if visible {
            visible_ms += 1000;
        }
        let can_launch = visible && !cancelled && !launched && (!cache || visible_ms >= 3000);
        assert_eq!(gate.ready(now), can_launch);
        match event % 12 {
            0 => {
                let ok = gate.presented(Some(now), now).is_ok();
                assert_eq!(ok, !visible && !cancelled && !launched);
                visible |= ok;
            }
            1 => assert!(gate.presented(None, now).is_err()),
            2 => {
                if can_launch {
                    assert_eq!(
                        commit_launch(&mut gate, now, now, u64::MAX, || false),
                        Ok(false)
                    );
                }
                gate.hold(now);
                visible = false;
            }
            3 | 4 => {
                if event % 12 == 4 {
                    assert_eq!(
                        commit_launch(&mut gate, now, now, now, || true),
                        Err(Reason::Deadline)
                    );
                }
                gate.cancel();
                cancelled = true;
                let reason = if event % 12 == 3 {
                    Reason::User
                } else {
                    Reason::Deadline
                };
                if launched {
                    assert_eq!(Report::interrupted(reason, false).result, Outcome::Unknown);
                }
            }
            5 => {
                let ok = commit_launch(&mut gate, now, now, u64::MAX, || true) == Ok(true);
                assert_eq!(ok, can_launch);
                launched |= ok;
            }
            6 => {
                let permitted = gate.execution() == ExecutionState::LaunchRequested
                    && gate.authentication() != AuthenticationState::Rejected;
                assert_eq!(gate.observe_execution_started().is_ok(), permitted);
                if permitted {
                    assert!(launched && !cancelled);
                    assert_ne!(gate.authentication(), AuthenticationState::Rejected);
                    running = true;
                }
            }
            7 => {
                let before = gate.authentication();
                let permitted = gate.execution() == ExecutionState::LaunchRequested
                    && before == AuthenticationState::Unknown;
                let accepted = *event >= 128;
                assert_eq!(gate.observe_authentication(accepted).is_ok(), permitted);
                let expected = match (permitted, accepted) {
                    (false, _) => before,
                    (true, true) => AuthenticationState::Accepted,
                    (true, false) => AuthenticationState::Rejected,
                };
                assert_eq!(gate.authentication(), expected);
                if permitted {
                    assert!(launched && !running && !cancelled);
                }
            }
            8 | 9 => {
                let before = gate.execution();
                let code = i32::from(event % 12 == 8);
                let report = Report::exited(&mut gate, ExitStatus::from_raw(code << 8));
                if before == ExecutionState::Running && code != 0 {
                    assert_eq!(report.result, Outcome::Failed);
                    assert_ne!(report.reason, Some(Reason::AuthenticationRejected));
                }
                if gate.authentication() == AuthenticationState::Rejected {
                    assert_ne!(report.result, Outcome::Success);
                    assert_ne!(report.status(), 0);
                }
                if before == ExecutionState::CancellationRequested {
                    assert_eq!(report.result, Outcome::Unknown);
                }
            }
            stopped => {
                let confirmed = stopped == 11;
                let pending = gate.execution() == ExecutionState::CancellationRequested;
                assert_eq!(gate.observe_stopped(confirmed).is_ok(), pending);
                if pending {
                    assert!(launched && cancelled);
                    let outcome = if confirmed {
                        Outcome::Cancelled
                    } else {
                        Outcome::Unknown
                    };
                    assert_eq!(gate.execution(), ExecutionState::Finished(outcome));
                }
            }
        }
    }
}

#[cfg(test)]
#[test]
fn presentation_and_execution_traces() {
    for cache in [false, true] {
        for end in [7, 6, 3, 4] {
            trace(cache, &[0, 1, 2, 0, 5, 5, end, 8, 5, 10]);
            trace(cache, &[0, 1, 1, 5, end, 9, 5]);
        }
        let mut seed = 71_u32;
        for _ in 0..4096 {
            let events = std::array::from_fn::<_, 16, _>(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            });
            trace(cache, &events);
        }
    }
}

#[test]
fn exhaustive_short_traces_include_both_authentication_results() {
    // 139 and 7 both select event 7. Their high bits distinguish success
    // and rejection. Include each of the other event selectors once.
    const EVENTS: [u8; 13] = [0, 1, 2, 3, 4, 5, 6, 7, 139, 8, 9, 10, 11];
    for cache in [false, true] {
        for mut n in 0..EVENTS.len().pow(4) {
            let events = std::array::from_fn::<_, 4, _>(|_| {
                let event = EVENTS[n % EVENTS.len()];
                n /= EVENTS.len();
                event
            });
            trace(cache, &events);
        }
    }
}

fn check_countdown(start: u64, elapsed: u64, now: u64, deadline: u64, valid: bool) {
    let mut gate = LaunchGate::new(true);
    let presented = gate.presented(Some(start), start);
    // Compute the reference condition by subtraction. An unrepresentable
    // three-second wait must not become a shorter one.
    let visible_long_enough = elapsed.checked_sub(start).is_some_and(|ms| ms >= 3000);
    assert_eq!(presented.is_ok(), u64::MAX - start >= 3000);
    let mut consumed = false;
    let result = commit_launch(&mut gate, elapsed, now, deadline, || {
        consumed = true;
        valid
    });
    assert_eq!(consumed, now < deadline && visible_long_enough);
    let expected = if now >= deadline {
        Err(Reason::Deadline)
    } else if !visible_long_enough {
        Err(Reason::Unavailable)
    } else {
        Ok(valid)
    };
    assert_eq!(result, expected);
    if consumed {
        assert!(!gate.ready(elapsed));
        assert_eq!(gate.needs_presentation(), !valid);
    }
}

#[test]
fn countdown_permit_and_expiry_boundaries() {
    for start in [0, 1, u64::MAX - 3000, u64::MAX - 2999, u64::MAX] {
        for delay in [0, 1, 2999, 3000, 3001] {
            for now in [0, 41, 42, 43, u64::MAX] {
                for valid in [false, true] {
                    check_countdown(start, start.saturating_add(delay), now, 42, valid);
                }
            }
        }
    }
}

#[cfg(kani)]
#[kani::proof]
fn countdown_and_commit() {
    check_countdown(
        kani::any(),
        kani::any(),
        kani::any(),
        kani::any(),
        kani::any(),
    );
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(9)]
fn bounded_presentation_and_execution() {
    let events: [u8; 8] = kani::any();
    trace(kani::any(), &events);
}
