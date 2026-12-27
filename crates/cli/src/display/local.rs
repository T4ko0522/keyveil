//! Local execution and Rune adapters. The request coordinator owns all decisions
//! about when to bind, commit, interrupt, present the result and end the lease.
use super::{snapshot, status};
#[cfg(test)]
mod tests;
use crate::{
    execution::{Execution, Report},
    request::{
        Commit, Effect, Event, Phase, RequestCoordinator, ResultView, Review, Route, Runtime,
        UiEffect, UiEvent, with_panel,
    },
};
use keyveil_core::Outcome;
use keyveil_daemon::{
    Client, Kind,
    lease::{Approver, LeaseSession, Spec},
};
use keyveil_history::Reason;
use keyveil_overlay::{LaunchPermit, OverlayState, PresentationGate, Scene, ui};
use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

type Owner<P> = Runtime<Report, P>;
const TICK: Duration = Duration::from_millis(35);

pub(crate) fn show(
    id: String,
    state: OverlayState,
    output: keyveil_core::Overlay,
    execution: Execution,
) -> Report {
    if execution.withdrawn() {
        return Report::interrupted(Reason::User, true);
    }
    let Ok(socket) = keyveil_daemon::socket_path() else {
        return Report::interrupted(Reason::Unavailable, true);
    };
    let deadline = Instant::now() + Duration::from_secs(120);
    let Ok(spec) = Spec::new(
        id.clone(),
        Kind::AgentSudo,
        deadline,
        Duration::from_millis(50),
        TICK,
    ) else {
        return Report::interrupted(Reason::Unavailable, true);
    };
    let deadline_ms = spec.deadline_ms();
    let Ok(lease) = Client::connect(&socket).and_then(|client| LeaseSession::start(client, spec))
    else {
        return Report::interrupted(Reason::Unavailable, true);
    };
    with_panel(state, output, move |open, panels| {
        let approver = lease.approver();
        let owner = Runtime::new(
            RequestCoordinator::new(Route::Local, deadline),
            lease,
            open,
            panels,
        );
        Local::new(id, deadline_ms, execution, &socket, approver).run(owner)
    })
    .unwrap_or_else(|_| Report::interrupted(Reason::Unavailable, false))
}

impl ResultView {
    pub(crate) fn display(self, state: &mut OverlayState) {
        state.scene = match self.outcome {
            Outcome::Success => Scene::Success,
            Outcome::Unknown => Scene::Unknown,
            _ => Scene::Error,
        };
        state.collapsed = self.outcome == Outcome::Success;
        if let Some(code) = self.code {
            let label = if state.japanese {
                "終了コード"
            } else {
                "Exit code"
            };
            state.details = format!("{label} {code}\n{}", state.details);
            if self.authentication_rejected {
                let message = if state.japanese {
                    "認証拒否"
                } else {
                    "Authentication rejected"
                };
                state.details.insert_str(0, &format!("{message} · "));
            }
        }
    }
}

struct Snapshot {
    closed: bool,
    finished: bool,
    held: bool,
    generation: u64,
    permit: LaunchPermit,
    visible: bool,
    gate: PresentationGate,
}

impl Snapshot {
    fn capture(state: &mut OverlayState) -> Self {
        Self {
            closed: state.closed,
            finished: ui::finished(state),
            held: state.held(),
            generation: state.presentation_generation(),
            permit: state.launch_permit(),
            visible: ui::command_visible(state),
            gate: state.presentation_gate(),
        }
    }
}

struct FrameRequest {
    generation: u64,
    since: Instant,
    requested: bool,
}

struct Local<'a> {
    approver: Approver,
    socket: &'a std::path::Path,
    grant: Option<std::path::PathBuf>,
    id: String,
    deadline_ms: u64,
    execution: Execution,
    origin: Instant,
    frames: mpsc::Receiver<UiEvent>,
    permit: Option<(u64, LaunchPermit)>,
    feedback: mpsc::Sender<UiEvent>,
    frame: Option<FrameRequest>,
    countdown: Option<Option<u8>>,
}

impl<'a> Local<'a> {
    fn new(
        id: String,
        deadline_ms: u64,
        execution: Execution,
        socket: &'a std::path::Path,
        approver: Approver,
    ) -> Self {
        let (feedback, frames) = mpsc::channel();
        Self {
            approver,
            socket,
            grant: None,
            id,
            deadline_ms,
            execution,
            origin: Instant::now(),
            permit: None,
            feedback,
            frames,
            frame: None,
            countdown: None,
        }
    }

    fn run(mut self, mut owner: Owner<impl LocalPanel>) -> Report {
        let mut status = None;
        let mut pending = None;
        let mut opened = None;
        loop {
            if self.execution.withdrawn() {
                self.feed(&mut owner, Event::Withdrawn);
            }
            while let Some(event) = owner.next_event() {
                self.feed(&mut owner, event);
            }
            self.feed(&mut owner, Event::Tick);
            if let Some(result) = owner.result() {
                return result;
            }
            if let Some(panel) = owner.panel() {
                let started = *opened.get_or_insert_with(Instant::now);
                let updates = status
                    .get_or_insert_with(|| status::Subscription::start(self.socket.to_path_buf()));
                let past_startup = !matches!(owner.phase(), Phase::Reviewing(_));
                let reply = snapshot::poll(&mut pending, started, past_startup, |tx| {
                    panel.snapshot(tx, updates.take());
                });
                match reply {
                    Ok(Some(snapshot)) => self.snapshot(&mut owner, snapshot),
                    Ok(None) => (),
                    Err(reason) => self.feed(&mut owner, Event::ExecutionFailed(reason)),
                }
            }
            // A presentation callback cannot launch by itself. A subsequent
            // snapshot must confirm that the prompt is still expanded.
            while let Ok(event) = self.frames.try_recv() {
                self.feed(&mut owner, Event::Ui(event));
            }
            self.observe_execution(&mut owner);
            thread::sleep(TICK);
        }
    }

    fn snapshot(&mut self, owner: &mut Owner<impl LocalPanel>, snapshot: Snapshot) {
        if snapshot.closed {
            let event = if snapshot.finished {
                UiEvent::Dismissed
            } else {
                UiEvent::CancelRequested
            };
            self.feed(owner, Event::Ui(event));
            return;
        }
        let generation = snapshot.generation;
        self.permit = Some((generation, snapshot.permit));
        self.feed(
            owner,
            Event::Ui(UiEvent::Visibility {
                generation,
                held: snapshot.held,
            }),
        );
        match *owner.phase() {
            Phase::Reviewing(Review::AwaitingFrame(g)) if g == generation => {
                let Some(frame) = &mut self.frame else { return };
                if frame.since.elapsed() > Duration::from_secs(5) {
                    self.feed(owner, Event::ExecutionFailed(Reason::UiTimeout));
                } else if !frame.requested
                    && frame.generation == g
                    && snapshot.visible
                    && frame.since.elapsed() >= Duration::from_millis(500)
                    && let Some(panel) = owner.panel()
                {
                    frame.requested = true;
                    panel.present(generation, snapshot.gate, self.feedback.clone());
                }
            }
            Phase::Reviewing(Review::AwaitingLocalReady(g))
                if g == generation && snapshot.visible =>
            {
                if self.execution.ready(self.elapsed()) {
                    self.feed(owner, Event::LocalReady(g));
                } else {
                    let seconds = self.execution.countdown();
                    if self.countdown != Some(seconds) {
                        self.countdown = Some(seconds);
                        self.feed(owner, Event::Countdown(g, seconds));
                    }
                }
            }
            _ => (),
        }
    }

    fn observe_execution(&mut self, owner: &mut Owner<impl LocalPanel>) {
        let event = match *owner.phase() {
            Phase::Reviewing(Review::Preparing(a) | Review::DrainingPreparation(a)) => self
                .execution
                .poll_prepared()
                .map(|result| Event::Prepared(a, result)),
            Phase::Committed => match self.execution.poll_child() {
                Ok(Some(report)) => Some(self.settled(report)),
                Ok(None) if self.execution.running() => Some(Event::RunningObserved),
                Ok(None) => None,
                Err(reason) => Some(Event::ExecutionFailed(reason)),
            },
            _ => None,
        };
        if let Some(event) = event {
            self.feed(owner, event);
        }
    }

    fn elapsed(&self) -> u64 {
        self.origin.elapsed().as_millis() as u64
    }

    fn feed(&mut self, owner: &mut Owner<impl LocalPanel>, event: Event<Report>) {
        owner.dispatch(event, |effect, panel| match effect {
            Effect::BindLocal => {
                self.grant = self
                    .socket
                    .parent()
                    .map(|dir| dir.join(format!("{}.permit", self.id)));
                let result = self
                    .execution
                    .bind(&self.id, self.deadline_ms)
                    .map_err(|_| Reason::Unavailable);
                if self.execution.withdrawn() {
                    Some(Event::Withdrawn)
                } else {
                    Some(Event::Bound(result))
                }
            }
            Effect::ArmLocal {
                received_at,
                generation,
            } => {
                self.frame = None;
                self.countdown = None;
                self.execution
                    .presented(received_at, self.origin)
                    .and_then(|()| self.execution.record_frame(&self.approver, generation))
                    .err()
                    .map(Event::ExecutionFailed)
            }
            Effect::PauseLocal => {
                self.execution.hold(self.elapsed());
                self.permit = None;
                (!self.approver.frame(None)).then_some(Event::ExecutionFailed(Reason::LeaseLost))
            }
            Effect::PrepareLocal(a) => self
                .execution
                .prepare(&self.id, self.elapsed(), a.generation)
                .err()
                .map(|reason| Event::Prepared(a, Err(reason))),
            Effect::SuspendLocal(a) => Some(Event::Suspended(a, self.execution.suspend())),
            Effect::TryCommit(a) => {
                let decision = match self.permit.take() {
                    Some((generation, permit)) if generation == a.generation => {
                        match self.execution.commit(self.elapsed(), &permit) {
                            Ok(true) => Commit::Won,
                            Ok(false) => Commit::Invalidated,
                            Err(reason) => Commit::Refused(reason),
                        }
                    }
                    _ => Commit::Invalidated,
                };
                Some(Event::CommitDecided(a, decision))
            }
            Effect::StartCommitted(a) => self
                .execution
                .approve(&self.approver, &self.id, a.generation)
                .and_then(|()| self.execution.launch())
                .err()
                .map(Event::ExecutionFailed),
            Effect::Interrupt(reason) => {
                let report = self.execution.stop(reason);
                Some(self.settled(report))
            }
            Effect::Ui(UiEffect::RequestFrame(generation)) => {
                self.frame = Some(FrameRequest {
                    generation,
                    since: Instant::now(),
                    requested: false,
                });
                None
            }
            Effect::Ui(effect) => {
                if let Some(panel) = panel {
                    panel.render(effect, self.feedback.clone());
                }
                None
            }
            Effect::PollQueued | Effect::CheckLease(_) | Effect::EndLease(_) => {
                unreachable!("owned by the shared runtime")
            }
        });
    }

    fn settled(&mut self, report: Report) -> Event<Report> {
        // No further launch is possible, even if the UI failed before Ready.
        if let Some(path) = self.grant.take() {
            let _ = std::fs::remove_file(path);
        }
        Event::Settled(report)
    }
}

trait LocalPanel {
    fn snapshot(
        &self,
        reply: mpsc::Sender<Snapshot>,
        update: Option<Option<keyveil_daemon::Status>>,
    );
    fn present(&self, generation: u64, gate: PresentationGate, reply: mpsc::Sender<UiEvent>);
    fn render(&self, effect: UiEffect, reply: mpsc::Sender<UiEvent>);
}

impl LocalPanel for ui::Panel {
    fn snapshot(
        &self,
        reply: mpsc::Sender<Snapshot>,
        update: Option<Option<keyveil_daemon::Status>>,
    ) {
        self.update_if(move |s, _| {
            let changed = update.is_some();
            if let Some(update) = update {
                status::apply(s, update);
            }
            let _ = reply.send(Snapshot::capture(s));
            changed
        });
    }

    fn present(&self, generation: u64, mut gate: PresentationGate, reply: mpsc::Sender<UiEvent>) {
        self.after_presented(move |s, outcome, _| {
            if s.presentation_generation() == generation {
                let event = if gate.confirm_frame(s, outcome) {
                    UiEvent::Presented {
                        generation,
                        received_at: Instant::now(),
                    }
                } else {
                    UiEvent::FrameRejected(generation)
                };
                let _ = reply.send(event);
            }
        });
    }

    fn render(&self, effect: UiEffect, reply: mpsc::Sender<UiEvent>) {
        match effect {
            UiEffect::Focus => ui::focus(self),
            UiEffect::ShowRunning => {
                self.update(move |s, tx| {
                    if !s.closed {
                        s.scene = Scene::Running;
                        s.collapsed = true;
                        tx.after_presented(move |_: &mut OverlayState, outcome, _| {
                            if outcome.is_presented() {
                                let _ = reply.send(UiEvent::RunningPresented(Instant::now()));
                            }
                        });
                    }
                });
            }
            UiEffect::ShowCountdown(generation, seconds) => self.update_if(move |s, _| {
                if s.closed || s.held() || s.presentation_generation() != generation {
                    return false;
                }
                let scene = if seconds.is_some() {
                    Scene::Countdown
                } else {
                    Scene::Agent
                };
                let changed = s.scene != scene || seconds.is_some_and(|n| s.countdown != n);
                s.scene = scene;
                if let Some(n) = seconds {
                    s.countdown = n;
                }
                changed
            }),
            UiEffect::ShowResult(view) => self.update(move |s, _| {
                if !s.closed {
                    view.display(s);
                }
            }),
            UiEffect::Open | UiEffect::Close | UiEffect::RequestFrame(_) => {
                unreachable!("handled by the owner")
            }
        }
    }
}
