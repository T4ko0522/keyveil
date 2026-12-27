use keyveil_daemon::{Command, Event, Kind, Manager};

#[test]
fn promotion_announces_the_grant_before_delivering_focus_once() {
    let mut manager = Manager::default();
    let request = |id: &str| Command::Request {
        id: id.into(),
        kind: Kind::Interaction,
        deadline_ms: 100,
    };
    manager.command(1, request("first"), 1);
    assert_eq!(manager.command(2, request("next"), 2), Event::Queued);
    manager.disconnect(1);
    assert_eq!(manager.command(3, Command::Focus, 3), Event::Focused);
    let id = String::from("next");
    assert_eq!(
        manager.command(2, Command::Poll, 4),
        Event::Granted { id: id.clone() }
    );
    assert_eq!(
        manager.command(2, Command::Poll, 5),
        Event::Focus { id: id.clone() }
    );
    assert_eq!(manager.command(2, Command::Poll, 6), Event::Granted { id });
}

#[test]
fn cancelling_a_queued_owner_cannot_transfer_the_grant_to_it() {
    let mut manager = Manager::default();
    for owner in 1..=3 {
        manager.command(
            owner,
            Command::Request {
                id: owner.to_string(),
                kind: Kind::SshSudo,
                deadline_ms: 100,
            },
            1,
        );
    }
    manager.disconnect(2);
    manager.disconnect(1);
    assert_eq!(manager.command(2, Command::Poll, 2), Event::Idle);
    assert_eq!(
        manager.command(3, Command::Poll, 3),
        Event::Granted { id: "3".into() }
    );
}

#[test]
fn touch_wait_can_replace_progress_only_after_input_and_release() {
    let mut manager = Manager::default();
    let request = |id: &str, kind| Command::Request {
        id: id.into(),
        kind,
        deadline_ms: 100,
    };
    let id = String::from("pin");
    manager.command(1, request(&id, Kind::Interaction), 1);
    assert_eq!(
        manager.command(2, request("touch", Kind::Touch), 2),
        Event::Queued
    );
    assert!(matches!(
        manager.command(1, Command::Poll, 3),
        Event::Granted { .. }
    ));
    let transfer = Command::ContinueNotification { id: id.clone() };
    assert!(matches!(
        manager.command(1, transfer, 4),
        Event::Granted { .. }
    ));
    assert_eq!(
        manager.command(1, Command::Poll, 5),
        Event::Revoked { id: id.clone() }
    );
    assert_eq!(manager.command(2, Command::Poll, 6), Event::Queued);
    manager.command(1, Command::Release { id }, 7);
    assert_eq!(
        manager.command(2, Command::Poll, 8),
        Event::Granted { id: "touch".into() }
    );
}

#[test]
fn a_touch_hint_cannot_hold_up_a_pin_retry() {
    let mut manager = Manager::default();
    let request = |kind| Command::Request {
        id: "same-id-different-owner".into(),
        kind,
        deadline_ms: 100,
    };
    manager.command(1, request(Kind::Touch), 1);
    assert_eq!(
        manager.command(2, request(Kind::Interaction), 2),
        Event::Queued
    );
    assert!(matches!(
        manager.command(1, Command::Poll, 3),
        Event::Revoked { .. }
    ));
    assert_eq!(manager.command(2, Command::Poll, 4), Event::Queued);
    manager.disconnect(1);
    assert!(matches!(
        manager.command(2, Command::Poll, 5),
        Event::Granted { .. }
    ));
}

#[test]
fn only_a_live_interaction_can_commit_at_release() {
    for (locked, now, expected) in [
        (true, 2, Event::Rejected),
        (false, 10, Event::Rejected),
        (false, 2, Event::Idle),
    ] {
        let mut manager = Manager::default();
        let id = String::from("input");
        manager.command(
            1,
            Command::Request {
                id: id.clone(),
                kind: Kind::Interaction,
                deadline_ms: 10,
            },
            1,
        );
        manager.set_locked(locked);
        let finish = Command::FinishInteraction { id };
        assert_eq!(manager.command(2, finish.clone(), now), Event::Rejected);
        assert_eq!(manager.command(1, finish.clone(), now), expected);
        assert_eq!(manager.command(1, finish, now), Event::Rejected);
        assert_eq!(manager.command(1, Command::Poll, now), Event::Idle);
    }
}

#[test]
fn continuing_as_notification_keeps_ownership_queue_and_deadline() {
    let mut manager = Manager::default();
    let request = |id: &str, kind| Command::Request {
        id: id.into(),
        kind,
        deadline_ms: 10,
    };
    manager.command(1, request("input", Kind::Interaction), 1);
    manager.command(2, request("next", Kind::Interaction), 1);
    let continue_display = Command::ContinueNotification { id: "input".into() };
    assert_eq!(
        manager.command(2, continue_display.clone(), 2),
        Event::Rejected
    );
    assert_eq!(
        manager.command(1, Command::ContinueNotification { id: "wrong".into() }, 2),
        Event::Rejected
    );
    assert_eq!(
        manager.command(1, continue_display.clone(), 2),
        Event::Granted { id: "input".into() }
    );
    assert_eq!(manager.status(2).kind, Some(Kind::Notification));
    assert_eq!(manager.status(2).queued, 1);
    assert_eq!(manager.command(1, continue_display, 2), Event::Rejected);
    assert_eq!(manager.command(2, Command::Poll, 2), Event::Queued);
    assert!(matches!(
        manager.command(1, Command::Poll, 10),
        Event::Revoked { .. }
    ));
    assert_eq!(
        manager.command(1, Command::Release { id: "input".into() }, 10),
        Event::Idle
    );
}

#[test]
fn invalid_interactions_cannot_continue_as_notifications() {
    for (kind, locked, cancel, now) in [
        (Kind::Interaction, true, false, 2),
        (Kind::Interaction, false, true, 2),
        (Kind::Interaction, false, false, 10),
        (Kind::Notification, false, false, 2),
        (Kind::AgentSudo, false, false, 2),
    ] {
        let mut manager = Manager::default();
        manager.command(
            1,
            Command::Request {
                id: "input".into(),
                kind,
                deadline_ms: 10,
            },
            1,
        );
        manager.set_locked(locked);
        if cancel {
            manager.command(1, Command::Cancel { id: "input".into() }, 2);
        }
        assert_eq!(
            manager.command(1, Command::ContinueNotification { id: "input".into() }, now),
            Event::Rejected
        );
        assert_eq!(
            manager.status(now).kind,
            if locked { None } else { Some(kind) }
        );
    }
}
