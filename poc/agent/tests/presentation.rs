//! Interleave the three production state machines with synthetic compositor events.
use keyveil_agent::{DirectChild, Invocation, LaunchGate};
use keyveil_daemon::{Command, Event, Kind, Manager};
use keyveil_overlay::PresentationGate;
fn request() -> Command {
    Command::Request {
        id: "41".into(),
        kind: Kind::AgentSudo,
        deadline_ms: 5000,
    }
}
#[test]
fn only_the_presented_owner_can_start_once() {
    let mut leases = Manager::default();
    let mut frame = PresentationGate::new(41, 2);
    let mut launch = LaunchGate::new(false);
    let command = Invocation::parse(
        &[
            "--impact",
            "test",
            "--",
            env!("CARGO_BIN_EXE_keyveil-agent-poc"),
            "echo",
            "literal",
        ]
        .map(String::from),
        "/tmp".into(),
    )
    .unwrap();
    assert_eq!(
        leases.command(1, request(), 0),
        Event::Granted { id: "41".into() }
    );
    assert_eq!(leases.command(2, request(), 0), Event::Rejected);
    for (id, generation, timestamp) in [(41, 1, Some(1)), (42, 2, Some(2)), (41, 2, None)] {
        assert!(!frame.confirm(id, generation, timestamp));
        assert!(DirectChild::spawn(&command, &mut launch, 2).is_err());
    }
    assert!(frame.confirm(41, 2, Some(3)));
    launch.presented(Some(3), 3).unwrap();
    assert_eq!(
        leases.command(1, Command::Poll, 3),
        Event::Granted { id: "41".into() }
    );
    let out = DirectChild::spawn(&command, &mut launch, 3)
        .unwrap()
        .wait_observed(&mut launch)
        .unwrap();
    assert_eq!(out.stdout, b"/tmp\n\"literal\"\n");
    assert_eq!(out.status.code(), Some(7));
    assert!(DirectChild::spawn(&command, &mut launch, 4).is_err());
}
#[test]
fn loss_during_countdown_prevents_execution() {
    for event in ["cancel", "disconnect", "lock", "deadline"] {
        let mut leases = Manager::default();
        let mut launch = LaunchGate::new(true);
        assert_eq!(
            leases.command(1, request(), 0),
            Event::Granted { id: "41".into() }
        );
        launch.presented(Some(2100), 2100).unwrap();
        match event {
            "cancel" => {
                leases.command(1, Command::Cancel { id: "41".into() }, 2300);
            }
            "disconnect" => leases.disconnect(1),
            "lock" => leases.set_locked(true),
            _ => leases.expire(5000),
        }
        let now = if event == "deadline" { 5000 } else { 2300 };
        assert!(!matches!(
            leases.command(1, Command::Poll, now),
            Event::Granted { .. }
        ));
        launch.cancel();
        assert!(!launch.ready(5100));
    }
}
