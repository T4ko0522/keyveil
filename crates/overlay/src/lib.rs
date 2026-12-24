//! UI state independent of authentication and native surfaces.
#[cfg(feature = "rune-ui")]
pub mod preview;
mod waiting;
pub use waiting::Waiting;
const SUCCESS_DURATION: f64 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    Touch,
    Agent,
    Secret,
    Confirm,
    Countdown,
    Running,
    Success,
    Error,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touch {
    Waiting,
    Confirmed,
    WaitingFinished,
    Unknown,
}

impl Touch {
    pub fn shows_check(self) -> bool {
        matches!(self, Self::Confirmed | Self::WaitingFinished)
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Event {
    ToggleCollapse,
    Hover(bool),
    ToggleCommand,
    TogglePlan,
    Selection(bool),
    Hidden(bool),
    Focus,
    Escape,
    Close,
    TouchConfirmed,
    WaitingFinished,
    WaitEnded,
}
#[derive(Debug)]
pub struct SourceLabel {
    pub name: String,
    pub prefix: &'static str,
}
impl From<&str> for SourceLabel {
    fn from(name: &str) -> Self {
        Self {
            name: name.into(),
            prefix: "",
        }
    }
}

#[derive(Debug)]
pub struct GitContext {
    pub repository: String,
    pub branch: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanTone {
    Plain,
    Source,
    Warning,
    Target,
    Added,
    Removed,
    Muted,
}

#[derive(Debug)]
pub struct ProviderSummary {
    pub note: String,
    /// Added and removed bytes, in that order.
    pub size: Option<(u64, u64)>,
    pub elapsed: Option<std::time::Duration>,
}

#[derive(Debug)]
pub struct ReviewPlan {
    pub summary: String,
    pub provider: Option<ProviderSummary>,
    pub text: String,
    pub highlights: Vec<(std::ops::Range<usize>, PlanTone)>,
}

impl ReviewPlan {
    pub fn new(summary: impl Into<String>) -> Self {
        Self {
            summary: summary.into(),
            provider: None,
            text: String::new(),
            highlights: Vec::new(),
        }
    }

    pub fn push(&mut self, tone: PlanTone, text: &str) {
        let start = self.text.len();
        self.text.push_str(text);
        if tone != PlanTone::Plain && !text.is_empty() {
            self.highlights.push((start..self.text.len(), tone));
        }
    }
}
#[cfg(feature = "rune-ui")]
#[derive(Debug)]
pub enum CredentialAnswer {
    Secret(rune::SecretString),
    Confirmed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialOperation {
    Gpg,
    Ssh,
    SshSign,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PasswordFeedback {
    #[default]
    Masked,
    Echo,
    Silent,
}

#[derive(Debug)]
pub struct OverlayState {
    permit: Option<LaunchPermit>,
    #[cfg(feature = "rune-ui")]
    keyboard: ui::keyboard::State,
    #[cfg(feature = "rune-ui")]
    pub secret: rune::SecretInput,
    pub password_feedback: PasswordFeedback,
    pub report_password_cancellation: bool,
    #[cfg(feature = "rune-ui")]
    answer: Option<CredentialAnswer>,
    pub scene: Scene,
    pub touch: Touch,
    #[cfg(feature = "rune-ui")]
    key_change: Option<keyveil_core::usb::Change>,
    pub waiting: Option<Waiting>,
    pub touch_progress: f32,
    pub collapsed: bool,
    peeking: bool,
    pub hidden: bool,
    #[cfg(feature = "rune-ui")]
    output_lost: bool,
    selecting: bool,
    presentation: u64,
    pub focused: bool,
    pub closed: bool,
    pub japanese: bool,
    pub countdown: u8,
    pub elapsed_seconds: f64,
    last_tick: f64,
    #[cfg(feature = "rune-ui")]
    mapped: bool,
    #[cfg(feature = "rune-ui")]
    on_demand_keys: bool,
    #[cfg(feature = "rune-ui")]
    hyprland_secret: bool,
    #[cfg(feature = "rune-ui")]
    remap_on_press: bool,
    #[cfg(feature = "rune-ui")]
    first_poll: Option<f64>,
    #[cfg(feature = "rune-ui")]
    exit_started: Option<f64>,
    last_scene: Scene,
    had_padlock: bool,
    pub details: String,
    pub directory: Option<String>,
    pub git: Option<GitContext>,
    pub secret_label: String,
    /// Advisory text from the current PIN prompt, without retry policy semantics.
    pub pin_notice: Option<String>,
    pub confirm_label: String,
    pub cancel_label: String,
    pub operation: Option<CredentialOperation>,
    /// Harness and provider display names, including provenance when applicable.
    pub sources: Option<(SourceLabel, SourceLabel)>,
    pub command: String,
    /// Original provider invocation shown while the elevation command is folded.
    pub provider_command: Option<String>,
    pub command_open: bool,
    pub plan: Option<ReviewPlan>,
    plan_open: bool,
    pub warnings: Vec<std::ops::Range<usize>>,
    pub heading: Option<String>,
    pub theme: Theme,
}
/// Shared linearization point for user cancellation and a single launch.
#[derive(Debug, Clone)]
pub struct LaunchPermit(std::sync::Arc<std::sync::atomic::AtomicBool>);
impl LaunchPermit {
    pub fn commit(&self) -> bool {
        self.0.swap(false, std::sync::atomic::Ordering::AcqRel)
    }
}
impl OverlayState {
    #[cfg(feature = "rune-ui")]
    pub fn take_answer(&mut self) -> Option<CredentialAnswer> {
        self.answer.take()
    }

    #[cfg(feature = "rune-ui")]
    pub fn cancel_credential(&mut self) {
        let credential = matches!(self.scene, Scene::Secret | Scene::Confirm) && !self.closed;
        self.event(Event::Close);
        if credential && self.report_password_cancellation {
            self.answer = Some(CredentialAnswer::Cancelled);
        }
    }

    #[cfg(feature = "rune-ui")]
    pub fn submit_credential(&mut self) {
        if self.closed || self.collapsed || self.hidden {
            return;
        }
        self.answer = match self.scene {
            Scene::Secret => Some(CredentialAnswer::Secret(self.secret.take_secret())),
            Scene::Confirm => Some(CredentialAnswer::Confirmed),
            _ => return,
        };
        self.secret.clear_and_hide();
        self.pin_notice = None;
        self.keyboard.clear();
        if let Some(operation) = self.operation
            && self.scene == Scene::Secret
        {
            self.scene = Scene::Running;
            self.focused = false;
            self.details.clear();
            self.secret_label.clear();
            self.heading = Some(
                match (operation, self.japanese) {
                    (CredentialOperation::Gpg, true) => "GnuPG · 署名中",
                    (CredentialOperation::Gpg, false) => "GnuPG · Signing",
                    (CredentialOperation::Ssh, true) => "SSH · 接続中",
                    (CredentialOperation::Ssh, false) => "SSH · Connecting",
                    (CredentialOperation::SshSign, true) => "SSH · 署名中",
                    (CredentialOperation::SshSign, false) => "SSH · Signing",
                }
                .into(),
            );
        } else {
            self.closed = true;
        }
    }

    pub fn held(&self) -> bool {
        self.collapsed || self.command_open || self.plan_open || self.hidden || self.selecting
    }
    pub fn presentation_generation(&self) -> u64 {
        self.presentation
    }
    fn invalidate_presentation(&mut self) {
        self.presentation = self.presentation.wrapping_add(1);
        if let Some(permit) = self.permit.take() {
            permit.0.store(false, std::sync::atomic::Ordering::Release);
        }
    }
    pub fn launch_permit(&mut self) -> LaunchPermit {
        let allowed = !self.closed && !self.held();
        self.permit
            .get_or_insert_with(|| {
                LaunchPermit(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                    allowed,
                )))
            })
            .clone()
    }
    pub fn completed_operation(
        operation: CredentialOperation,
        theme: Theme,
        japanese: bool,
    ) -> Self {
        let mut state = Self::new(Scene::Success);
        state.theme = theme;
        state.japanese = japanese;
        state.operation = Some(operation);
        state.finish_operation();
        state
    }

    pub fn wait_for_signing_touch(&mut self) {
        if self.closed || self.scene != Scene::Running {
            return;
        }
        let heading = match (self.operation, self.japanese) {
            (Some(CredentialOperation::Gpg), true) => "OpenPGP · タッチ待ちの可能性",
            (Some(CredentialOperation::Gpg), false) => "OpenPGP · Touch may be required",
            (Some(CredentialOperation::SshSign), true) => "SSH · キーにタッチ",
            (Some(CredentialOperation::SshSign), false) => "SSH · Touch your security key",
            _ => return,
        };
        self.scene = Scene::Touch;
        self.heading = Some(heading.into());
    }

    pub fn finish_operation(&mut self) {
        let Some(operation) = self.operation else {
            return;
        };
        self.scene = Scene::Success;
        self.heading = Some(
            match (operation, self.japanese) {
                (CredentialOperation::Gpg, true) => "GnuPG · 署名完了",
                (CredentialOperation::Gpg, false) => "GnuPG · Signed",
                (CredentialOperation::Ssh, true) => "SSH · 接続完了",
                (CredentialOperation::Ssh, false) => "SSH · Connected",
                (CredentialOperation::SshSign, true) => "SSH · 署名完了",
                (CredentialOperation::SshSign, false) => "SSH · Signed",
            }
            .into(),
        );
    }

    pub fn new(scene: Scene) -> Self {
        Self {
            permit: None,
            scene,
            #[cfg(feature = "rune-ui")]
            keyboard: Default::default(),
            #[cfg(feature = "rune-ui")]
            secret: rune::SecretInput::empty(),
            password_feedback: PasswordFeedback::Masked,
            report_password_cancellation: false,
            #[cfg(feature = "rune-ui")]
            answer: None,
            touch: Touch::Waiting,
            #[cfg(feature = "rune-ui")]
            key_change: None,
            waiting: None,
            touch_progress: 0.,
            collapsed: false,
            peeking: false,
            hidden: false,
            #[cfg(feature = "rune-ui")]
            output_lost: false,
            selecting: false,
            presentation: 0,
            focused: false,
            closed: false,
            japanese: true,
            countdown: 3,
            elapsed_seconds: 0.,
            last_tick: 0.,
            #[cfg(feature = "rune-ui")]
            mapped: false,
            #[cfg(feature = "rune-ui")]
            on_demand_keys: false,
            #[cfg(feature = "rune-ui")]
            hyprland_secret: false,
            #[cfg(feature = "rune-ui")]
            remap_on_press: false,
            #[cfg(feature = "rune-ui")]
            first_poll: None,
            #[cfg(feature = "rune-ui")]
            exit_started: None,
            last_scene: scene,
            had_padlock: false,
            details: String::new(),
            directory: None,
            git: None,
            secret_label: String::new(),
            pin_notice: None,
            confirm_label: String::new(),
            cancel_label: String::new(),
            operation: None,
            sources: None,
            command: String::new(),
            provider_command: None,
            command_open: false,
            plan: None,
            plan_open: false,
            warnings: Vec::new(),
            heading: None,
            theme: Theme::default(),
        }
    }
    pub fn expanded(&self) -> bool {
        !self.collapsed || self.peeking
    }
    pub fn event(&mut self, event: Event) {
        if matches!(
            event,
            Event::Close | Event::ToggleCollapse | Event::ToggleCommand | Event::TogglePlan
        ) || (matches!(event, Event::Escape) && self.focused)
            || matches!(event, Event::Hidden(value) if self.hidden != value)
            || matches!(event, Event::Selection(value) if self.selecting != value)
            || (matches!(event, Event::Focus) && self.collapsed)
        {
            self.invalidate_presentation();
        }
        #[cfg(feature = "rune-ui")]
        if matches!(
            event,
            Event::ToggleCollapse | Event::Close | Event::Hidden(true)
        ) || (matches!(event, Event::Escape) && self.focused)
        {
            self.secret.clear_and_hide();
            self.keyboard.clear();
            self.answer = None;
        }
        match event {
            Event::ToggleCommand => self.command_open = !self.command_open,
            Event::TogglePlan if self.plan.is_some() => {
                self.plan_open = !self.plan_open;
            }
            Event::Selection(value) => self.selecting = value,
            Event::Hidden(value) => {
                self.hidden = value;
                if value {
                    #[cfg(feature = "rune-ui")]
                    {
                        self.key_change = None;
                    }
                    self.focused = false;
                    self.peeking = false;
                }
            }
            Event::ToggleCollapse => {
                self.peeking = false;
                self.collapsed = !self.collapsed;
                self.command_open = false;
                self.plan_open = false;
                self.focused = false;
            }
            Event::Hover(inside) if self.collapsed && !self.closed => {
                self.peeking = inside;
                if !inside {
                    self.command_open = false;
                    self.plan_open = false;
                    self.focused = false;
                    #[cfg(feature = "rune-ui")]
                    {
                        self.secret.clear_and_hide();
                        self.keyboard.clear();
                    }
                }
            }
            Event::Focus if !self.closed => {
                self.peeking = false;
                self.collapsed = false;
            }
            Event::Escape if self.focused => self.closed = true,
            Event::Close => self.closed = true,
            Event::TouchConfirmed => self.touch = Touch::Confirmed,
            Event::WaitingFinished if self.touch == Touch::Waiting => {
                self.touch = Touch::WaitingFinished
            }
            Event::WaitEnded if self.touch == Touch::Waiting => self.touch = Touch::Unknown,
            _ => (),
        }
    }
    pub fn tick(&mut self, now: f64) {
        if self.sources.is_none()
            && matches!(self.scene, Scene::Secret | Scene::Confirm | Scene::Agent)
        {
            self.had_padlock = true;
        }
        if self.scene != self.last_scene {
            self.last_scene = self.scene;
            self.elapsed_seconds = 0.;
            self.last_tick = now;
        }
        let delta = (now - self.last_tick).max(0.);
        self.last_tick = now;
        self.elapsed_seconds += delta;
        if self.touch.shows_check() {
            self.touch_progress = if self.theme.animation {
                (self.touch_progress + delta as f32 / 0.32).min(1.)
            } else {
                1.
            };
        }
        if self.scene == Scene::Countdown && self.sources.is_none() {
            self.countdown = (3. - self.elapsed_seconds).ceil().max(0.) as u8;
        }
        if self.scene == Scene::Success && self.elapsed_seconds >= SUCCESS_DURATION {
            self.event(Event::Close);
        }
    }
    pub fn label(&self) -> &'static str {
        match (self.scene, self.japanese) {
            (Scene::Touch, true) if self.touch == Touch::Confirmed => "タッチを確認",
            (Scene::Touch, false) if self.touch == Touch::Confirmed => "Touch detected",
            (Scene::Touch, true) if self.touch == Touch::WaitingFinished => "待機終了",
            (Scene::Touch, false) if self.touch == Touch::WaitingFinished => "Waiting ended",
            (Scene::Touch, true) => "キーにタッチ",
            (Scene::Touch, false) => "Touch your security key",
            (Scene::Agent, true) => "エージェント不明 · モデル不明",
            (Scene::Agent, false) => "Unknown agent · Unknown model",
            (Scene::Secret, true) => "秘密入力のプレビュー",
            (Scene::Secret, false) => "Secret input preview",
            (Scene::Confirm, true) => "確認のプレビュー",
            (Scene::Confirm, false) => "Confirmation preview",
            (Scene::Countdown, true) => "実行まで",
            (Scene::Countdown, false) => "Starting in",
            (Scene::Running, true) => "実行中",
            (Scene::Running, false) => "Running",
            (Scene::Success, true) => "完了",
            (Scene::Success, false) => "Completed",
            (Scene::Error, true) => "失敗",
            (Scene::Error, false) => "Failed",
            (Scene::Unknown, true) => "結果不明",
            (Scene::Unknown, false) => "Result unknown",
        }
    }
}
#[cfg(feature = "rune-ui")]
pub mod ui;
/// A presentation acknowledgement is valid for one leased request generation only.
pub struct PresentationGate {
    request: u64,
    generation: u64,
    active: bool,
}
impl PresentationGate {
    pub fn new(request: u64, generation: u64) -> Self {
        Self {
            request,
            generation,
            active: true,
        }
    }
    pub fn revoke(&mut self) {
        self.active = false;
    }
    pub fn confirm(&mut self, request: u64, generation: u64, timestamp: Option<u64>) -> bool {
        if self.active
            && self.request == request
            && self.generation == generation
            && timestamp.is_some()
        {
            self.active = false;
            true
        } else {
            false
        }
    }
}

pub use keyveil_core::Theme;

#[cfg(test)]
mod launch_tests {
    use super::*;
    #[test]
    fn close_or_collapse_revokes_pending_launch() {
        for event in [Event::Close, Event::Escape, Event::ToggleCollapse] {
            let mut s = OverlayState::new(Scene::Agent);
            s.focused = true;
            let permit = s.launch_permit();
            s.event(event);
            assert!(!permit.commit());
        }
    }
    #[test]
    fn launch_can_only_be_committed_once() {
        let mut state = OverlayState::new(Scene::Countdown);
        let permit = state.launch_permit();
        assert!(permit.commit());
        assert!(!permit.commit());
    }
}
