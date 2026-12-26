//! Approval model and opt-in loopback OpenSSH observations, never a remote API.
#[path = "remote/mod.rs"]
mod remote;
#[test]
fn host_identity_user_and_every_displayed_field_are_bound() {
    let shown = example();
    let mut changed = Vec::new();
    for change in 0..11 {
        let mut other = shown.clone();
        match change {
            0 => other.host = "other".into(),
            1 => other.login = "other".into(),
            2 => other.run_as = "other".into(),
            3 => other.session += 1,
            4 => other.id += 1,
            5 => other.impact = "different".into(),
            6 => other.command = "/bin/false".into(),
            7 => other.args = vec!["a b".into()],
            8 => other.cwd = "/tmp".into(),
            9 => other.verified = false,
            _ => other.host_key = "other key".into(),
        }
        changed.push(other);
    }
    for other in changed {
        let mut gate = Gate::new(shown.clone());
        gate.approve(&shown, true);
        assert!(!gate.start(&other, Auth::Cached));
        assert!(!gate.start(&shown, Auth::Cached));
    }
}

#[test]
fn explicit_local_approval_and_remote_authorization_are_both_required() {
    let request = example();
    for auth in [Auth::Denied, Auth::Cached, Auth::Reauthenticated] {
        for accepted in [false, true] {
            let mut gate = Gate::new(request.clone());
            assert!(!gate.start(&request, auth));
            gate.approve(&request, accepted);
            assert_eq!(gate.start(&request, auth), accepted && auth != Auth::Denied);
            assert!(!gate.start(&request, auth));
        }
    }
}

#[test]
fn withdrawal_and_loss_are_terminal_before_and_after_start() {
    let request = example();
    for started in [false, true] {
        for stop_confirmed in [false, true] {
            let mut gate = Gate::new(request.clone());
            gate.approve(&request, true);
            if started {
                assert!(gate.start(&request, Auth::Reauthenticated));
            }
            gate.withdraw(stop_confirmed);
            assert_eq!(
                gate.phase,
                if started && !stop_confirmed {
                    Phase::Unknown
                } else {
                    Phase::Cancelled
                }
            );
            gate.approve(&request, true);
            assert!(!gate.start(&request, Auth::Cached));
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Displayed {
    session: u64,
    id: u64,
    verified: bool,
    host_key: String,
    host: String,
    login: String,
    run_as: String,
    impact: String,
    command: String,
    args: Vec<String>,
    cwd: String,
}
fn example() -> Displayed {
    Displayed {
        session: 1,
        id: 7,
        verified: true,
        host_key: "hypothetical verified key".into(),
        host: "one.invalid".into(),
        login: "demo".into(),
        run_as: "root".into(),
        impact: "fixture".into(),
        command: "/bin/echo".into(),
        args: vec!["a".into(), "b".into()],
        cwd: "/test".into(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Auth {
    Denied,
    Cached,
    Reauthenticated,
}
#[derive(Debug, PartialEq, Eq)]
enum Phase {
    Presented,
    Approved,
    Running,
    Rejected,
    Cancelled,
    Unknown,
}
struct Gate {
    shown: Displayed,
    phase: Phase,
}
impl Gate {
    fn new(shown: Displayed) -> Self {
        let phase = if shown.verified {
            Phase::Presented
        } else {
            Phase::Rejected
        };
        Self { shown, phase }
    }
    // Simulate a deliberate local button press on the expanded, verified presentation.
    fn approve(&mut self, current: &Displayed, accepted: bool) {
        if self.phase == Phase::Presented {
            self.phase = if accepted && current == &self.shown {
                Phase::Approved
            } else {
                Phase::Rejected
            };
        }
    }
    fn start(&mut self, current: &Displayed, auth: Auth) -> bool {
        if self.phase != Phase::Approved {
            return false;
        }
        if auth == Auth::Denied || current != &self.shown {
            self.phase = Phase::Rejected;
            return false;
        }
        self.phase = Phase::Running;
        true
    }
    fn withdraw(&mut self, confirmed: bool) {
        self.phase = match self.phase {
            Phase::Running if !confirmed => Phase::Unknown,
            Phase::Running | Phase::Presented | Phase::Approved => Phase::Cancelled,
            _ => return,
        };
    }
}
