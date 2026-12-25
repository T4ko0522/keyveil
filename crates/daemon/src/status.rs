use super::*;

/// Only public state is serialized. No request identifier or caller context is exposed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Idle,
    Active,
    Revoked,
    Locked,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub state: State,
    pub kind: Option<Kind>,
    pub queued: usize,
    pub elapsed_ms: u64,
}
impl Manager {
    pub fn status(&self, now: u64) -> Status {
        let active = self.active.as_ref();
        Status {
            state: if self.locked {
                State::Locked
            } else {
                match active {
                    Some(lease) if lease.revoked.is_some() => State::Revoked,
                    Some(_) => State::Active,
                    None => State::Idle,
                }
            },
            kind: if self.locked {
                None
            } else {
                active.map(|lease| lease.kind)
            },
            queued: self.queue.len(),
            elapsed_ms: if self.locked {
                0
            } else {
                active.map_or(0, |lease| now.saturating_sub(lease.started) / 1000 * 1000)
            },
        }
    }
}
/// A separate connection that can only read status frames.
pub struct StatusClient {
    reader: BufReader<UnixStream>,
}
impl StatusClient {
    pub fn shutdown_handle(&self) -> io::Result<UnixStream> {
        self.reader.get_ref().try_clone()
    }
    pub fn connect(path: &Path, watch: bool) -> io::Result<Self> {
        let mut client = Client::connect(path)?;
        serde_json::to_writer(client.reader.get_mut(), &Command::Status { watch })?;
        client.reader.get_mut().write_all(b"\n")?;
        Ok(Self {
            reader: client.reader,
        })
    }
    pub fn read(&mut self) -> io::Result<Status> {
        let value = serde_json::from_slice(&read_frame(&mut self.reader)?)?;
        self.reader.get_mut().set_read_timeout(None)?;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subscriptions_never_receive_or_retain_a_lease() {
        let mut manager = Manager::default();
        assert_eq!(
            manager.command(1, Command::Status { watch: true }, 0),
            Event::Rejected
        );
        manager.command(
            2,
            Command::Request {
                id: "a".into(),
                kind: Kind::Notification,
                deadline_ms: 10000,
            },
            0,
        );
        let _ = manager.status(1000);
        manager.disconnect(1);
        assert_eq!(
            manager.command(2, Command::Poll, 1000),
            Event::Granted { id: "a".into() }
        );
        manager.set_locked(true);
        manager.set_locked(false);
        assert_eq!(manager.lock_generation(), 1);
        manager.set_locked(false);
        manager.set_locked(true);
        manager.set_locked(true);
        assert_eq!(manager.lock_generation(), 2);
    }
    #[test]
    fn public_status_tracks_queue_expiry_and_lock_without_context() {
        let mut manager = Manager::default();
        assert_eq!(manager.status(100).state, State::Idle);
        manager.command(
            1,
            Command::Request {
                id: "private".into(),
                kind: Kind::AgentSudo,
                deadline_ms: 4000,
            },
            100,
        );
        manager.command(
            2,
            Command::Request {
                id: "other".into(),
                kind: Kind::Notification,
                deadline_ms: 5000,
            },
            200,
        );
        let status = manager.status(1100);
        assert_eq!(status.state, State::Active);
        assert_eq!(status.kind, Some(Kind::AgentSudo));
        assert_eq!(status.queued, 1);
        assert_eq!(status.elapsed_ms, 1000);
        assert!(!serde_json::to_string(&status).unwrap().contains("private"));
        manager.expire(4000);
        assert_eq!(manager.status(4000).state, State::Revoked);
        manager.set_locked(true);
        assert_eq!(manager.status(4000).state, State::Locked);
        assert_eq!(manager.status(4000).queued, 0);
        manager.set_locked(false);
        assert_eq!(manager.status(4000).state, State::Revoked);
        manager.disconnect(1);
        assert_eq!(manager.status(4000).state, State::Idle);
    }
}

#[cfg(test)]
#[test]
fn subscriber_receives_even_brief_lock_and_queue_transitions() {
    let mut manager = Manager::default();
    let events = manager.subscribe(99, 0);
    assert_eq!(events.try_recv().unwrap().state, State::Idle);
    for owner in [1, 2] {
        manager.command(
            owner,
            Command::Request {
                id: owner.to_string(),
                kind: Kind::Interaction,
                deadline_ms: 100,
            },
            0,
        );
    }
    manager.set_locked(true);
    manager.set_locked(false);
    assert_eq!(events.try_recv().unwrap().state, State::Active);
    assert_eq!(events.try_recv().unwrap().queued, 1);
    assert_eq!(events.try_recv().unwrap().state, State::Locked);
    assert_eq!(events.try_recv().unwrap().state, State::Revoked);
    manager.disconnect(1);
    assert_eq!(events.try_recv().unwrap().state, State::Idle);
}

impl Manager {
    pub fn subscribe(&mut self, owner: u64, now: u64) -> std::sync::mpsc::Receiver<Status> {
        self.expire(now);
        let (tx, rx) = std::sync::mpsc::sync_channel(32);
        let initial = self.status(now);
        if tx.try_send(initial.clone()).is_err() {
            return rx;
        }
        self.last_status = Some(initial);
        self.subscribers.insert(owner, tx);
        rx
    }
    pub(super) fn publish(&mut self) {
        if self.subscribers.is_empty() {
            return;
        }
        let status = self.status(self.observed_ms);
        if self.last_status.as_ref() == Some(&status) {
            return;
        }
        // A stalled reader must reconnect for a fresh snapshot instead of losing transitions.
        self.subscribers
            .retain(|_, tx| tx.try_send(status.clone()).is_ok());
        self.last_status = Some(status);
    }
}

#[cfg(test)]
#[test]
fn stalled_reader_is_dropped_and_can_resubscribe() {
    let mut m = Manager::default();
    let slow = m.subscribe(1, 0);
    for _ in 0..50 {
        m.set_locked(true);
        m.set_locked(false);
    }
    assert!(slow.try_iter().count() < 101);
    assert_eq!(
        slow.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Disconnected)
    );
    assert_eq!(m.subscribe(2, 0).try_recv().unwrap().state, State::Idle);
}
