//! Local approval belongs to one live display lease. The marker in the
//! runtime directory is for cancellation and service lifetime only.
use super::{Event, Kind, Manager};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Presentation {
    pub generation: u64,
    pub digest: [u8; 32],
    pub cache: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launch {
    pub id: String,
    pub digest: [u8; 32],
    pub deadline_ms: u64,
    pub cache: bool,
    pub generation: u64,
    pub presenter: i32,
    pub terminal: i32,
    pub sid: i32,
}

#[derive(Debug, Clone, Default)]
pub(super) enum Approval {
    #[default]
    Pending,
    Displayed(Presentation),
    Held(Presentation),
    Ready(Launch),
    Consumed,
}

impl Manager {
    pub(super) fn frame(&mut self, owner: u64, frame: Option<Presentation>) -> Event {
        let Some(l) = self.active.as_mut().filter(|l| {
            !self.locked
                && l.kind == Kind::AgentSudo
                && l.owner == owner
                && l.announced
                && l.revoked.is_none()
        }) else {
            return Event::Rejected;
        };
        l.approval = match (&l.approval, frame) {
            (Approval::Pending, Some(first)) => Approval::Displayed(first),
            (Approval::Displayed(current), None) => Approval::Held(*current),
            (Approval::Held(old), Some(next))
                if next.generation > old.generation
                    && next.digest == old.digest
                    && next.cache == old.cache =>
            {
                Approval::Displayed(next)
            }
            _ => return Event::Rejected,
        };
        Event::Granted { id: l.id.clone() }
    }

    fn live_local(&mut self, launch: &Launch, now: u64) -> Option<&mut super::Lease> {
        self.active.as_mut().filter(|l| {
            !self.locked
                && l.kind == Kind::AgentSudo
                && l.announced
                && l.id == launch.id
                && l.revoked.is_none()
                && l.deadline == launch.deadline_ms
                && now < l.deadline
                && (!launch.cache || now >= l.started.saturating_add(3000))
        })
    }

    pub fn approve_sudo(&mut self, owner: u64, launch: Launch, now: u64) -> Event {
        let Some(lease) = self.live_local(&launch, now) else {
            return Event::Rejected;
        };
        let shown = Presentation {
            generation: launch.generation,
            digest: launch.digest,
            cache: launch.cache,
        };
        if lease.owner != owner
            || !matches!(lease.approval, Approval::Displayed(frame) if frame == shown)
        {
            return Event::Rejected;
        }
        lease.approval = Approval::Ready(launch);
        Event::Granted {
            id: lease.id.clone(),
        }
    }

    pub fn claim_sudo(&mut self, launch: &Launch, now: u64) -> Event {
        let Some(lease) = self.live_local(launch, now) else {
            return Event::Rejected;
        };
        if !matches!(&lease.approval, Approval::Ready(expected) if expected == launch) {
            return Event::Rejected;
        }
        lease.approval = Approval::Consumed;
        Event::Granted {
            id: lease.id.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Command;

    fn setup() -> (Manager, Launch) {
        let mut manager = Manager::default();
        let launch = Launch {
            id: "local".into(),
            digest: [4; 32],
            deadline_ms: 100,
            cache: false,
            generation: 3,
            presenter: 21,
            terminal: 22,
            sid: 12,
        };
        manager.command(
            1,
            Command::Request {
                id: launch.id.clone(),
                kind: Kind::AgentSudo,
                deadline_ms: launch.deadline_ms,
            },
            0,
        );
        (manager, launch)
    }

    #[test]
    fn a_lease_alone_cannot_authorize_an_unpresented_command() {
        let (mut manager, launch) = setup();
        assert_eq!(manager.approve_sudo(1, launch, 1), Event::Rejected);
    }

    fn display(launch: &Launch) -> Command {
        Command::SudoFrame(Some(Presentation {
            generation: launch.generation,
            digest: launch.digest,
            cache: launch.cache,
        }))
    }

    #[test]
    fn a_hold_requires_a_new_frame_with_the_original_digest() {
        let (mut m, mut launch) = setup();
        let granted = Event::Granted {
            id: launch.id.clone(),
        };
        assert_eq!(m.command(2, display(&launch), 1), Event::Rejected);
        assert_eq!(m.command(1, display(&launch), 1), granted);
        assert_eq!(m.command(1, Command::SudoFrame(None), 2), granted);
        assert_eq!(m.approve_sudo(1, launch.clone(), 3), Event::Rejected);
        assert_eq!(m.command(1, display(&launch), 4), Event::Rejected);
        launch.generation += 1;
        let changed = Launch {
            digest: [6; 32],
            ..launch.clone()
        };
        assert_eq!(m.command(1, display(&changed), 5), Event::Rejected);
        assert_eq!(m.command(1, display(&launch), 6), granted);
        assert_eq!(m.approve_sudo(1, changed, 7), Event::Rejected);
        assert_eq!(m.approve_sudo(1, launch, 8), granted);
    }

    #[test]
    fn only_the_presenting_owner_can_authorize_one_exact_launch() {
        let (mut manager, launch) = setup();
        manager.command(1, display(&launch), 1);
        assert_eq!(manager.claim_sudo(&launch, 1), Event::Rejected);
        assert_eq!(manager.approve_sudo(2, launch.clone(), 2), Event::Rejected);
        let granted = Event::Granted {
            id: launch.id.clone(),
        };
        assert_eq!(manager.approve_sudo(1, launch.clone(), 3), granted);
        for other in [
            Launch {
                id: "another".into(),
                ..launch.clone()
            },
            Launch {
                digest: [5; 32],
                ..launch.clone()
            },
            Launch {
                deadline_ms: 101,
                ..launch.clone()
            },
            Launch {
                generation: 4,
                ..launch.clone()
            },
            Launch {
                cache: true,
                ..launch.clone()
            },
            Launch {
                presenter: 31,
                ..launch.clone()
            },
            Launch {
                terminal: 32,
                ..launch.clone()
            },
            Launch {
                sid: 13,
                ..launch.clone()
            },
        ] {
            assert_eq!(manager.claim_sudo(&other, 4), Event::Rejected);
        }
        assert_eq!(manager.claim_sudo(&launch, 5), granted);
        assert_eq!(manager.claim_sudo(&launch, 6), Event::Rejected);
        assert_eq!(manager.approve_sudo(1, launch, 7), Event::Rejected);
    }

    #[test]
    fn revocation_lock_disconnect_and_deadline_invalidate_an_approval() {
        for cause in ["release", "lock", "cancel", "disconnect", "expire"] {
            let (mut manager, launch) = setup();
            manager.command(1, display(&launch), 1);
            assert!(matches!(
                manager.approve_sudo(1, launch.clone(), 1),
                Event::Granted { .. }
            ));
            let id = launch.id.clone();
            match cause {
                "release" => {
                    manager.command(1, Command::Release { id }, 2);
                }
                "lock" => manager.set_locked(true),
                "cancel" => {
                    manager.command(1, Command::Cancel { id }, 2);
                }
                "disconnect" => manager.disconnect(1),
                _ => (),
            }
            assert_eq!(
                manager.claim_sudo(&launch, if cause == "expire" { 100 } else { 3 }),
                Event::Rejected,
                "{cause}"
            );
        }
    }
}
