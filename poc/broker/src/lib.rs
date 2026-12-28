//! P17. Synthetic operations only. No commands, prompts or credentials on the wire.
#![forbid(unsafe_code)]

use rustix::rand::{GetRandomFlags, getrandom};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
pub const LIFETIME: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Ui,
    Executor,
    Adapter,
    Session,
}

// Issued by the listener. Two connections with the same UID are distinct owners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Peer(pub Role, pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Purpose {
    Launch(u8),
    Input(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub id: [u8; 16],
    pub purpose: Purpose,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Action {
    Unlock,
    Lock,
    Begin(Purpose),
    Inspect,
    Prepare(Request),
    Confirm(Request),
    Consume(Request),
    Cancel(Request),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reply {
    Denied,
    Accepted,
    Pending(Request),
    Released,
}

#[derive(Default)]
pub struct Broker {
    monitor: Option<Peer>,
    pending: Option<Operation>,
}

struct Operation {
    request: Request,
    owner: Peer,
    deadline: Instant,
    target: Option<Peer>,
    display: Option<Peer>,
    confirmed: bool,
}

impl Broker {
    pub fn disconnect(&mut self, peer: Peer) {
        if self.monitor == Some(peer) {
            self.monitor = None;
            self.pending = None;
        } else if self.pending.as_ref().is_some_and(|op| {
            op.owner == peer || op.target == Some(peer) || op.display == Some(peer)
        }) {
            self.pending = None;
        }
    }

    pub fn handle(&mut self, peer: Peer, action: Action, now: Instant) -> Reply {
        use Action::*;
        use Reply::*;
        if self.pending.as_ref().is_some_and(|op| now >= op.deadline) {
            self.pending = None;
        }
        match (peer.0, action) {
            (Role::Session, Lock) if self.monitor == Some(peer) => {
                self.disconnect(peer);
                Accepted
            }
            (Role::Session, Unlock) if self.monitor.is_none() => {
                self.monitor = Some(peer);
                Accepted
            }
            _ if self.monitor.is_none() => Denied,
            (Role::User, Begin(purpose @ Purpose::Launch(_)))
            | (Role::Adapter, Begin(purpose @ Purpose::Input(_)))
                if self.pending.is_none() =>
            {
                // This distinguishes equal requests across restarts. It grants no authority.
                let mut id = [0; 16];
                if getrandom(&mut id, GetRandomFlags::empty()) != Ok(id.len()) {
                    return Denied;
                }
                let request = Request { id, purpose };
                self.pending = Some(Operation {
                    owner: peer,
                    deadline: now + LIFETIME,
                    request,
                    target: (peer.0 == Role::Adapter).then_some(peer),
                    display: None,
                    confirmed: false,
                });
                Pending(request)
            }
            _ => {
                let Some(op) = &mut self.pending else {
                    return Denied;
                };
                match action {
                    Cancel(r) if op.owner == peer && r == op.request => {
                        self.pending = None;
                        Accepted
                    }
                    Prepare(r)
                        if peer.0 == Role::Executor && r == op.request && op.target.is_none() =>
                    {
                        op.target = Some(peer);
                        Accepted
                    }
                    Inspect
                        if peer.0 == Role::Ui && op.target.is_some() && op.display.is_none() =>
                    {
                        op.display = Some(peer);
                        Pending(op.request)
                    }
                    Confirm(r) if op.display == Some(peer) && r == op.request && !op.confirmed => {
                        op.confirmed = true;
                        Accepted
                    }
                    Consume(r) if op.target == Some(peer) && r == op.request && op.confirmed => {
                        self.pending = None;
                        Released
                    }
                    _ => Denied,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action::*, Purpose::*, Reply::*, Role::*, *};

    #[test]
    fn restarting_cannot_alias_the_first_request_of_the_previous_instance() {
        let (ui, adapter, session) = (Peer(Ui, 1), Peer(Adapter, 2), Peer(Session, 3));
        let now = Instant::now();
        let start = |b: &mut Broker| {
            assert_eq!(b.handle(session, Unlock, now), Accepted);
            let Pending(r) = b.handle(adapter, Begin(Input(2)), now) else {
                panic!()
            };
            assert_eq!(b.handle(ui, Inspect, now), Pending(r));
            r
        };
        let old = {
            let mut broker = Broker::default();
            let request = start(&mut broker);
            assert_eq!(broker.handle(ui, Confirm(request), now), Accepted);
            request
        };
        let mut broker = Broker::default();
        assert_eq!(broker.handle(adapter, Consume(old), now), Denied);
        let new = start(&mut broker);
        assert_eq!(broker.handle(ui, Confirm(old), now), Denied);
        assert_eq!(broker.handle(ui, Confirm(new), now), Accepted);
        assert_eq!(broker.handle(adapter, Consume(old), now), Denied);
        assert_eq!(broker.handle(adapter, Consume(new), now), Released);
    }

    #[test]
    fn only_the_owning_connection_can_cancel() {
        let mut broker = Broker::default();
        let now = Instant::now();
        let user = Peer(User, 1);
        let mut send = |peer, op| broker.handle(peer, op, now);
        assert_eq!(send(Peer(Session, 4), Unlock), Accepted);
        let Pending(r) = send(user, Begin(Launch(3))) else {
            panic!()
        };
        assert_eq!(send(Peer(User, 2), Cancel(r)), Denied);
        assert_eq!(send(user, Cancel(r)), Accepted);
        assert_eq!(send(Peer(Executor, 3), Prepare(r)), Denied);
    }

    #[test]
    fn lock_timeout_and_disconnect_each_end_a_confirmed_request() {
        #[derive(Debug)]
        enum Loss {
            Disconnect(Peer),
            LockScreen,
            Timeout,
        }
        use Loss::*;
        let (owner, ui, exec, session) = (
            Peer(User, 1),
            Peer(Ui, 2),
            Peer(Executor, 3),
            Peer(Session, 4),
        );
        for loss in [
            Disconnect(owner),
            Disconnect(ui),
            Disconnect(exec),
            Disconnect(session),
            Timeout,
            LockScreen,
        ] {
            let mut broker = Broker::default();
            let mut now = Instant::now();
            broker.handle(session, Unlock, now);
            let Pending(r) = broker.handle(owner, Begin(Launch(9)), now) else {
                panic!()
            };
            assert_eq!(broker.handle(exec, Prepare(r), now), Accepted);
            assert_eq!(broker.handle(ui, Inspect, now), Pending(r));
            assert_eq!(broker.handle(ui, Confirm(r), now), Accepted);
            match loss {
                LockScreen => {
                    assert_eq!(broker.handle(session, Lock, now), Accepted);
                    assert_eq!(broker.handle(session, Unlock, now), Accepted);
                }
                Disconnect(p) => broker.disconnect(p),
                Timeout => now += LIFETIME,
            }
            assert_eq!(broker.handle(exec, Consume(r), now), Denied, "{loss:?}");
        }
    }

    #[test]
    fn only_the_initiating_adapter_can_receive_an_input_grant() {
        let mut broker = Broker::default();
        let now = Instant::now();
        let mut send = |peer, op| broker.handle(peer, op, now);
        let (adapter, ui) = (Peer(Adapter, 1), Peer(Ui, 2));
        assert_eq!(send(Peer(Session, 4), Unlock), Accepted);
        assert_eq!(send(Peer(User, 3), Begin(Input(1))), Denied);
        let Pending(r) = send(adapter, Begin(Input(1))) else {
            panic!("request denied")
        };
        assert_eq!(send(Peer(Executor, 5), Prepare(r)), Denied);
        assert_eq!(send(ui, Inspect), Pending(r));
        assert_eq!(send(Peer(Ui, 6), Confirm(r)), Denied);
        assert_eq!(send(ui, Confirm(r)), Accepted);
        assert_eq!(send(Peer(Adapter, 7), Consume(r)), Denied);
        assert_eq!(send(adapter, Consume(r)), Released);
        assert_eq!(send(adapter, Consume(r)), Denied);
    }

    #[test]
    fn one_presentation_releases_one_matching_operation() {
        let mut broker = Broker::default();
        let now = Instant::now();
        let mut send = |peer, op| broker.handle(peer, op, now);
        let (user, ui, exec) = (Peer(User, 1), Peer(Ui, 2), Peer(Executor, 3));
        assert_eq!(send(user, Begin(Launch(5))), Denied);
        assert_eq!(send(Peer(Session, 4), Unlock), Accepted);
        let Pending(request) = send(user, Begin(Launch(5))) else {
            panic!("request denied")
        };
        assert_eq!(request.purpose, Launch(5));
        assert_eq!(send(exec, Prepare(request)), Accepted);
        assert_eq!(send(ui, Confirm(request)), Denied);
        assert_eq!(send(ui, Inspect), Pending(request));
        assert_eq!(send(user, Confirm(request)), Denied);
        assert_eq!(send(exec, Consume(request)), Denied);
        assert_eq!(send(ui, Confirm(request)), Accepted);
        assert_eq!(send(Peer(Executor, 5), Consume(request)), Denied);
        assert_eq!(
            send(
                exec,
                Consume(Request {
                    purpose: Launch(6),
                    ..request
                })
            ),
            Denied
        );
        assert_eq!(send(exec, Consume(request)), Released);
        assert_eq!(send(exec, Consume(request)), Denied);
    }
}
