//! SSH owns approval data and the remote transport; Runtime owns UI and lease.
use super::*;
use keyveil_cli::request::{
    Commit, Effect, Event, PanelEvent, RequestCoordinator, Route, Runtime, UiEffect, UiEvent,
};

struct Ssh<'a> {
    link: Option<Connection>,
    request: &'a Request,
    deadline: Instant,
    shown: Option<u64>,
    approval: Option<(u64, bool, keyveil_overlay::LaunchPermit)>,
    approval_frame: Option<String>,
}

#[derive(Default)]
struct FrameEvidence {
    visibility: Option<u64>,
    pending: Option<Frame>,
}

impl FrameEvidence {
    fn receive(
        &mut self,
        frames: &mpsc::Receiver<Frame>,
        visibility: Option<u64>,
    ) -> Option<Frame> {
        if let Some(generation) = visibility
            && self.visibility.is_none_or(|old| generation >= old)
        {
            self.visibility = Some(generation);
        }
        if self
            .pending
            .is_some_and(|(generation, _)| self.visibility.is_some_and(|shown| generation < shown))
        {
            self.pending = None;
        }
        for frame in frames.try_iter() {
            if self.visibility.is_some_and(|shown| frame.0 < shown) {
                continue;
            }
            if self.pending.is_none_or(|old| frame.0 >= old.0) {
                self.pending = Some(frame);
            }
        }
        // Different channels can expose a frame after try_recv reported an
        // empty snapshot. Keep it until that snapshot establishes visibility.
        if self
            .pending
            .is_some_and(|(generation, _)| self.visibility == Some(generation))
        {
            self.pending.take()
        } else {
            None
        }
    }
}

pub(super) fn monitor<P: MonitorUi>(
    lease: LeaseSession,
    link: Connection,
    request: &Request,
    deadline: Instant,
    open: mpsc::Sender<()>,
    panels: mpsc::Receiver<PanelEvent<P>>,
) -> ResultCode {
    let mut runtime = Runtime::new(
        RequestCoordinator::new(Route::Ssh, deadline),
        lease,
        open,
        panels,
    );
    let mut ssh = Ssh {
        link: Some(link),
        request,
        deadline,
        shown: None,
        approval: None,
        approval_frame: None,
    };
    let (presented, frames) = mpsc::channel();
    let mut evidence = FrameEvidence::default();
    let mut pending_snapshot: Option<mpsc::Receiver<Snapshot>> = None;
    loop {
        while let Some(event) = runtime.next_event() {
            runtime.dispatch(event, |effect, panel| ssh.apply(effect, panel));
        }
        if let Some(event) = ssh.poll() {
            runtime.dispatch(event, |effect, panel| ssh.apply(effect, panel));
        }
        runtime.dispatch(Event::Tick, |effect, panel| ssh.apply(effect, panel));
        if let Some(result) = runtime.result() {
            return result;
        }
        if let Some(panel) = runtime.panel() {
            if pending_snapshot.is_none() {
                let (reply, snapshot) = mpsc::channel();
                panel.snapshot(reply, presented.clone(), ssh.shown);
                pending_snapshot = Some(snapshot);
            }
            let Some(snapshot) = pending_snapshot.as_ref().map(mpsc::Receiver::try_recv) else {
                continue;
            };
            match snapshot {
                Ok((closed, held, generation, permit)) => {
                    pending_snapshot = None;
                    runtime.dispatch(
                        Event::Ui(UiEvent::Visibility { generation, held }),
                        |effect, panel| ssh.apply(effect, panel),
                    );
                    // Visibility, timestamped frame, then approval, including when
                    // all three arrive in one UI callback.
                    if let Some((generation, received_at)) =
                        evidence.receive(&frames, Some(generation))
                    {
                        ssh.shown = Some(generation);
                        runtime.dispatch(
                            Event::Ui(UiEvent::Presented {
                                generation,
                                received_at,
                            }),
                            |effect, panel| ssh.apply(effect, panel),
                        );
                    }
                    if closed {
                        runtime.dispatch(Event::Ui(UiEvent::CancelRequested), |effect, panel| {
                            ssh.apply(effect, panel)
                        });
                    } else if let Some(permit) = permit {
                        ssh.approval = Some((generation, held, permit));
                        runtime
                            .dispatch(Event::Ui(UiEvent::Approved(generation)), |effect, panel| {
                                ssh.apply(effect, panel)
                            });
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    pending_snapshot = None;
                    runtime.dispatch(Event::Ui(UiEvent::Failed), |effect, panel| {
                        ssh.apply(effect, panel)
                    });
                }
                Err(mpsc::TryRecvError::Empty) => {
                    if let Some((generation, received_at)) = evidence.receive(&frames, None) {
                        ssh.shown = Some(generation);
                        runtime.dispatch(
                            Event::Ui(UiEvent::Presented {
                                generation,
                                received_at,
                            }),
                            |effect, panel| ssh.apply(effect, panel),
                        );
                    }
                }
            }
        }
        thread::sleep(TICK);
    }
}

impl Ssh<'_> {
    fn poll(&mut self) -> Option<Event<ResultCode>> {
        let link = self.link.as_mut()?;
        match link.ready() {
            Ok(true) if link.sent => {
                let result = link.result().unwrap_or(ResultCode::Unknown);
                // Teardown must finish before Settled permits returning the lease.
                drop(self.link.take());
                Some(Event::Settled(result))
            }
            Ok(false) => None,
            _ => Some(Event::ExecutionFailed(Reason::SessionLost)),
        }
    }

    fn apply<P: MonitorUi>(
        &mut self,
        effect: Effect,
        panel: Option<&P>,
    ) -> Option<Event<ResultCode>> {
        match effect {
            Effect::Ui(UiEffect::Focus) => {
                if let Some(panel) = panel {
                    panel.focus();
                }
                None
            }
            Effect::Ui(UiEffect::RequestFrame(_)) => {
                self.shown = None;
                None
            }
            Effect::Ui(UiEffect::ShowRunning) => {
                if let Some(panel) = panel {
                    panel.running();
                }
                None
            }
            Effect::TryCommit(attempt) => {
                let decision = if self
                    .link
                    .as_ref()
                    .is_none_or(|link| link.sent || link.ready().unwrap_or(true))
                {
                    Commit::Refused(Reason::SessionLost)
                } else if self
                    .request
                    .approve(self.link.as_ref().map_or("", |link| link.id.as_str()))
                    .map(|frame| self.approval_frame = Some(frame))
                    .is_err()
                {
                    Commit::Refused(Reason::Unavailable)
                } else if self
                    .approval
                    .as_ref()
                    .is_some_and(|(generation, held, permit)| {
                        *generation == attempt.generation
                            && commit_approval(self.shown, *generation, *held, permit)
                    })
                {
                    Commit::Won
                } else {
                    Commit::Invalidated
                };
                Some(Event::CommitDecided(attempt, decision))
            }
            Effect::StartCommitted(_) => {
                // A winning permit is never reused, including when time expires
                // before any bytes can be written.
                if Instant::now() >= self.deadline {
                    return Some(Event::ExecutionFailed(Reason::Deadline));
                }
                let result = match (self.link.as_mut(), self.approval_frame.take()) {
                    (Some(link), Some(approval)) => link.approve(&approval),
                    _ => Err(io::ErrorKind::NotConnected.into()),
                };
                Some(if result.is_ok() {
                    Event::RunningObserved
                } else {
                    Event::ExecutionFailed(Reason::SessionLost)
                })
            }
            Effect::Interrupt(_) => {
                // A complete result already received wins over simultaneous UI
                // cancellation; an incomplete send/result remains inconclusive.
                let result = self.link.as_mut().map_or(ResultCode::Denied, |link| {
                    if link.sent {
                        if link.ready().unwrap_or(false) {
                            link.result().unwrap_or(ResultCode::Unknown)
                        } else {
                            ResultCode::Unknown
                        }
                    } else {
                        ResultCode::Denied
                    }
                });
                drop(self.link.take());
                self.approval = None;
                self.approval_frame = None;
                Some(Event::Settled(result))
            }
            Effect::Ui(UiEffect::Open | UiEffect::Close)
            | Effect::PollQueued
            | Effect::CheckLease(_)
            | Effect::EndLease(_)
            | Effect::Ui(UiEffect::ShowCountdown(..) | UiEffect::ShowResult(_))
            | Effect::BindLocal
            | Effect::ArmLocal { .. }
            | Effect::PauseLocal
            | Effect::PrepareLocal(_)
            | Effect::SuspendLocal(_) => unreachable!("effect not owned by SSH"),
        }
    }
}
