//! One client connection per display request. Only the worker performs socket I/O.
//! A background poll can revoke a grant but cannot satisfy an explicit check.
use crate::{Client, Command, Event as Reply, Kind};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub struct Spec {
    id: String,
    kind: Kind,
    deadline: Deadline,
    queued_poll: Duration,
    active_poll: Duration,
}

#[derive(Clone, Copy)]
struct Deadline {
    monotonic: Instant,
    wall_ms: u64,
}

impl Deadline {
    fn remaining(self) -> Result<Duration, Loss> {
        let elapsed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Loss::Deadline)?;
        let wall = Duration::from_millis(self.wall_ms).saturating_sub(elapsed);
        let left = self
            .monotonic
            .saturating_duration_since(Instant::now())
            .min(wall);
        if left.is_zero() {
            Err(Loss::Deadline)
        } else {
            Ok(left)
        }
    }
}

impl Spec {
    pub fn new(
        id: String,
        kind: Kind,
        deadline: Instant,
        queued_poll: Duration,
        active_poll: Duration,
    ) -> io::Result<Self> {
        if queued_poll.is_zero() || active_poll.is_zero() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let end = SystemTime::now()
            .checked_add(deadline.saturating_duration_since(Instant::now()))
            .ok_or(io::ErrorKind::InvalidInput)?;
        let deadline_ms = end
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_millis()
            .try_into()
            .map_err(io::Error::other)?;
        let deadline = Deadline {
            monotonic: deadline,
            wall_ms: deadline_ms,
        };
        Ok(Self {
            id,
            kind,
            deadline,
            queued_poll,
            active_poll,
        })
    }

    /// Shared with the local execution binding. Never renewed after queueing.
    pub fn deadline_ms(&self) -> u64 {
        self.deadline.wall_ms
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Check(CheckId),
    ContinueNotification(CheckId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Release,
    FinishInteraction,
    Disconnect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndResult {
    Released,
    InteractionAccepted,
    Rejected,
    Disconnected,
    Unconfirmed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loss {
    Rejected,
    QueueEnded,
    Revoked,
    Deadline,
    Transport,
    Protocol,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The queue interval elapsed. Recheck the source before poll_queued.
    Queued,
    Granted,
    Focus,
    Checked(CheckId),
    Continued(CheckId),
    Lost(Loss),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitError {
    Busy,
    Inactive,
    NotInteraction,
}

enum Message {
    Review(Command, Sender<bool>),
    PollQueued,
    Submit(Operation),
    End(End),
}

/// The launch decision travels on the same connection as the display lease.
/// A poll reply can never acknowledge it.
pub struct Approver(Sender<Message>);

impl Approver {
    pub fn approve(&self, launch: crate::Launch) -> bool {
        self.send(Command::ApproveSudo(launch))
    }

    pub fn frame(&self, presentation: Option<crate::Presentation>) -> bool {
        self.send(Command::SudoFrame(presentation))
    }

    fn send(&self, command: Command) -> bool {
        let (reply, result) = mpsc::channel();
        self.0.send(Message::Review(command, reply)).is_ok()
            && matches!(result.recv_timeout(Duration::from_secs(2)), Ok(true))
    }
}

#[derive(PartialEq, Eq)]
enum State {
    Acquiring,
    Queued,
    Active,
    Pending,
    Lost,
}

/// Dropping the handle disconnects. An explicit Release is never inferred from Drop.
pub struct LeaseSession {
    requests: Sender<Message>,
    events: Receiver<Event>,
    worker: thread::JoinHandle<EndResult>,
    active: Arc<AtomicBool>,
    deadline: Deadline,
    state: State,
    kind: Kind,
}

impl LeaseSession {
    pub fn approver(&self) -> Approver {
        Approver(self.requests.clone())
    }

    pub fn start(client: Client, spec: Spec) -> io::Result<Self> {
        let (requests, inbox) = mpsc::channel();
        let (outbox, events) = mpsc::channel();
        let active = Arc::new(AtomicBool::new(false));
        let deadline = spec.deadline;
        let kind = spec.kind;
        let worker = Worker {
            client,
            spec,
            inbox,
            outbox,
            active: active.clone(),
        };
        let worker = thread::Builder::new()
            .name("display-lease".into())
            .spawn(move || worker.run())?;
        Ok(Self {
            requests,
            events,
            worker,
            active,
            deadline,
            state: State::Acquiring,
            kind,
        })
    }

    /// A final check immediately before consuming a permit or sending an answer.
    pub fn is_active(&self) -> bool {
        matches!(self.state, State::Active | State::Pending)
            && self.active.load(Ordering::Acquire)
            && self.deadline.remaining().is_ok()
    }

    /// Allow a single queue poll after the owner checks withdrawal. An idle
    /// worker must never re-request a display for a caller that has gone away.
    pub fn poll_queued(&mut self) -> Result<(), SubmitError> {
        if self.state != State::Queued || self.deadline.remaining().is_err() {
            return Err(SubmitError::Inactive);
        }
        self.requests
            .send(Message::PollQueued)
            .map_err(|_| SubmitError::Inactive)?;
        self.state = State::Acquiring;
        Ok(())
    }

    pub fn submit(&mut self, operation: Operation) -> Result<(), SubmitError> {
        if !self.is_active() {
            return Err(SubmitError::Inactive);
        }
        if self.state == State::Pending {
            return Err(SubmitError::Busy);
        }
        if matches!(operation, Operation::ContinueNotification(_)) && self.kind != Kind::Interaction
        {
            return Err(SubmitError::NotInteraction);
        }
        self.requests
            .send(Message::Submit(operation))
            .map_err(|_| SubmitError::Inactive)?;
        self.state = State::Pending;
        Ok(())
    }

    /// Lost is terminal. The owner still decides how to end the connection.
    pub fn next_event(&mut self, timeout: Duration) -> Option<Event> {
        if self.state == State::Lost {
            return None;
        }
        let event = match self.events.recv_timeout(timeout) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => return None,
            Err(RecvTimeoutError::Disconnected) => Event::Lost(Loss::Transport),
        };
        match event {
            Event::Granted | Event::Checked(_) => self.state = State::Active,
            Event::Continued(_) => {
                self.state = State::Active;
                self.kind = Kind::Notification;
            }
            Event::Lost(_) => self.state = State::Lost,
            Event::Queued => self.state = State::Queued,
            Event::Focus => (),
        }
        Some(event)
    }

    pub fn end(self, mode: End) -> EndResult {
        let mode = if matches!(self.state, State::Acquiring | State::Queued) {
            End::Disconnect
        } else {
            mode
        };
        let _ = self.requests.send(Message::End(mode));
        self.worker.join().unwrap_or(EndResult::Unconfirmed)
    }
}

struct Worker {
    client: Client,
    spec: Spec,
    inbox: Receiver<Message>,
    outbox: Sender<Event>,
    active: Arc<AtomicBool>,
}

impl Worker {
    fn run(mut self) -> EndResult {
        match self.drive() {
            Ok(end) => self.end(end),
            Err(loss) => {
                let was_active = self.active.swap(false, Ordering::AcqRel);
                // Expiry between frames leaves the connection usable. A timed-out
                // exchange can still have a reply in flight, so never reuse it.
                let can_end =
                    was_active && matches!(loss, Loss::Revoked | Loss::Rejected | Loss::Deadline);
                let reason = if loss == Loss::Transport && self.spec.deadline.remaining().is_err() {
                    Loss::Deadline
                } else {
                    loss
                };
                let _ = self.outbox.send(Event::Lost(reason));
                if can_end {
                    while let Ok(message) = self.inbox.recv() {
                        if let Message::End(end) = message {
                            return self.end(end);
                        }
                    }
                }
                EndResult::Disconnected
            }
        }
    }

    fn drive(&mut self) -> Result<End, Loss> {
        let mut command = Command::Request {
            id: self.spec.id.clone(),
            kind: self.spec.kind,
            deadline_ms: self.spec.deadline_ms(),
        };
        let mut queued = false;
        loop {
            match self.exchange(&command)? {
                Reply::Granted { id } if id == self.spec.id => break,
                Reply::Queued => {
                    queued = true;
                    if self.wait(self.spec.queued_poll)?.is_some() {
                        return Ok(End::Disconnect);
                    }
                    self.spec.deadline.remaining()?;
                    self.emit(Event::Queued)?;
                    match self.wait(self.spec.deadline.remaining()?)? {
                        Some(Message::PollQueued) => (),
                        Some(_) => return Ok(End::Disconnect),
                        None => return Err(Loss::Deadline),
                    }
                    command = Command::Poll;
                }
                Reply::Idle if queued => return Err(Loss::QueueEnded),
                Reply::Rejected => return Err(Loss::Rejected),
                _ => return Err(Loss::Protocol),
            }
        }
        self.active.store(true, Ordering::Release);
        self.emit(Event::Granted)?;
        loop {
            let operation = match self.wait(self.spec.active_poll)? {
                Some(Message::Review(command, reply)) => {
                    if self.spec.kind != Kind::AgentSudo
                        || matches!(&command, Command::ApproveSudo(launch)
                            if launch.id != self.spec.id || launch.deadline_ms != self.spec.deadline_ms())
                    {
                        return Err(Loss::Protocol);
                    }
                    let accepted = matches!(
                        self.exchange(&command)?,
                        Reply::Granted {id} if id == self.spec.id
                    );
                    reply.send(accepted).map_err(|_| Loss::Transport)?;
                    if !accepted {
                        return Err(Loss::Rejected);
                    }
                    continue;
                }
                Some(Message::End(end)) => return Ok(end),
                Some(Message::PollQueued) => return Err(Loss::Protocol),
                Some(Message::Submit(op)) => Some(op),
                None => None,
            };
            let transfer = matches!(operation, Some(Operation::ContinueNotification(_)));
            let command = if transfer {
                Command::ContinueNotification {
                    id: self.spec.id.clone(),
                }
            } else {
                Command::Poll
            };
            match self.exchange(&command)? {
                Reply::Granted { id } if id == self.spec.id => (),
                Reply::Focus { id } if !transfer && id == self.spec.id => {
                    self.emit(Event::Focus)?
                }
                Reply::Revoked { id } if id == self.spec.id => return Err(Loss::Revoked),
                Reply::Rejected if transfer => return Err(Loss::Rejected),
                _ => return Err(Loss::Protocol),
            }
            match operation {
                Some(Operation::Check(id)) => self.emit(Event::Checked(id))?,
                Some(Operation::ContinueNotification(id)) => {
                    self.spec.kind = Kind::Notification;
                    self.emit(Event::Continued(id))?;
                }
                None => (),
            }
        }
    }

    fn emit(&self, event: Event) -> Result<(), Loss> {
        self.outbox.send(event).map_err(|_| Loss::Transport)
    }

    fn wait(&self, interval: Duration) -> Result<Option<Message>, Loss> {
        let timeout = self.spec.deadline.remaining()?.min(interval);
        match self.inbox.recv_timeout(timeout) {
            Ok(message) => Ok(Some(message)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Ok(Some(Message::End(End::Disconnect))),
        }
    }

    fn exchange(&mut self, command: &Command) -> Result<Reply, Loss> {
        let timeout = self.spec.deadline.remaining()?.min(Duration::from_secs(1));
        let reply = self.send(command, timeout)?;
        self.spec.deadline.remaining()?;
        Ok(reply)
    }

    fn send(&mut self, command: &Command, timeout: Duration) -> Result<Reply, Loss> {
        let until = Instant::now() + timeout;
        let socket = self.client.reader.get_ref();
        socket
            .set_write_timeout(Some(timeout))
            .map_err(|_| Loss::Transport)?;
        self.client
            .send_checked(command, |reader| {
                // SO_RCVTIMEO alone would start a new time budget for every fragment.
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                reader.get_ref().set_read_timeout(Some(left))
            })
            .map_err(|_| Loss::Transport)
    }

    fn end(&mut self, end: End) -> EndResult {
        let valid = self.active.swap(false, Ordering::AcqRel);
        let id = self.spec.id.clone();
        let mut timeout = Duration::from_secs(1);
        let command = match end {
            End::Disconnect => return EndResult::Disconnected,
            End::Release => Command::Release { id },
            End::FinishInteraction if valid && self.spec.kind == Kind::Interaction => {
                let Ok(remaining) = self.spec.deadline.remaining() else {
                    return EndResult::Rejected;
                };
                timeout = timeout.min(remaining);
                Command::FinishInteraction { id }
            }
            End::FinishInteraction => return EndResult::Rejected,
        };
        match (end, self.send(&command, timeout)) {
            (End::Release, Ok(Reply::Idle)) => EndResult::Released,
            (End::FinishInteraction, Ok(Reply::Idle)) if self.spec.deadline.remaining().is_ok() => {
                EndResult::InteractionAccepted
            }
            (_, Ok(Reply::Rejected)) => EndResult::Rejected,
            _ => EndResult::Unconfirmed,
        }
    }
}
