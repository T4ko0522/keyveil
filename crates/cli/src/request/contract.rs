use keyveil_core::Outcome;
use keyveil_daemon::lease::{self, CheckId};
use keyveil_history::Reason;
use std::time::Instant;

pub type Generation = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attempt {
    pub generation: Generation,
    pub check: CheckId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Local,
    Ssh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Review {
    AwaitingVisibility,
    AwaitingFrame(Generation),
    Held(Generation),
    AwaitingLocalReady(Generation),
    AwaitingSshApproval(Generation),
    Preparing(Attempt),
    Checking(Attempt),
    // A hold drains any pending operation before the session receives H.
    DrainingPreparation(Attempt),
    DrainingCheck(Attempt),
    Suspending(Attempt),
    Committing(Attempt),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase<R> {
    Acquiring,
    Binding,
    Reviewing(Review),
    Committed,
    Interrupting,
    PresentingResult(R),
    Closing(R),
    Ending(R),
    Done(R),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SudoEnd {
    Release,
    Disconnect,
}

impl From<SudoEnd> for lease::End {
    fn from(mode: SudoEnd) -> Self {
        match mode {
            SudoEnd::Release => Self::Release,
            SudoEnd::Disconnect => Self::Disconnect,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResultView {
    pub outcome: Outcome,
    pub code: Option<i32>,
    pub authentication_rejected: bool,
}

pub trait Resolution: Copy {
    fn result_view(&self) -> Option<ResultView>;
    fn sudo_end(&self) -> SudoEnd;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UiEvent {
    Visibility {
        generation: Generation,
        held: bool,
    },
    /// The UI has already checked visibility and a timestamped frame.
    Presented {
        generation: Generation,
        received_at: Instant,
    },
    FrameRejected(Generation),
    Approved(Generation),
    RunningPresented(Instant),
    CancelRequested,
    Dismissed,
    Failed,
    /// The UI event loop returned. A close request alone cannot release a lease.
    Exited,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Commit {
    Won,
    Invalidated,
    Refused(Reason),
}

#[derive(Debug, Clone, Copy)]
pub enum Event<R> {
    Lease(lease::Event),
    LeaseEnded(lease::EndResult),
    /// Opening failed before a panel existed. No further UI exit is pending.
    OpenFailed(Reason),
    Ui(UiEvent),
    Withdrawn,
    Tick,
    Bound(Result<(), Reason>),
    Countdown(Generation, Option<u8>),
    LocalReady(Generation),
    Prepared(Attempt, Result<(), Reason>),
    Suspended(Attempt, Result<(), Reason>),
    CommitDecided(Attempt, Commit),
    RunningObserved,
    ExecutionFailed(Reason),
    Settled(R),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiEffect {
    Open,
    Focus,
    RequestFrame(Generation),
    ShowCountdown(Generation, Option<u8>),
    ShowRunning,
    ShowResult(ResultView),
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Effect {
    Ui(UiEffect),
    PollQueued,
    BindLocal,
    ArmLocal {
        generation: Generation,
        received_at: Instant,
    },
    PauseLocal,
    PrepareLocal(Attempt),
    SuspendLocal(Attempt),
    CheckLease(CheckId),
    TryCommit(Attempt),
    StartCommitted(Attempt),
    Interrupt(Reason),
    EndLease(SudoEnd),
}
