use keyveil_daemon::{Command, Event, Kind, Manager};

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
