//! UI state independent of authentication and native surfaces.
#[cfg(feature = "rune-ui")]
pub mod preview;
mod waiting;
pub use waiting::Waiting;
const SUCCESS_DURATION: f64 = 1.5;
const PROBLEM_DURATION: f64 = 4.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    Touch,
    Agent,
    Secret,
    Information,
    Confirm,
    Countdown,
    Running,
    Acknowledged,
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

#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitContext {
    pub repository: String,
    pub branch: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PlanTone {
    Plain,
    Source,
    Warning,
    Target,
    Added,
    Removed,
    Muted,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderSummary {
    pub note: String,
    /// Added and removed bytes, in that order.
    pub size: Option<(u64, u64)>,
    pub elapsed: Option<std::time::Duration>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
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
    Age,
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
    presentation_owner: u64,
    #[cfg(feature = "rune-ui")]
    keyboard: ui::keyboard::State,
    #[cfg(feature = "rune-ui")]
    pub secret: rune::SecretInput,
    #[cfg(feature = "rune-ui")]
    pub repeat_secret: rune::SecretInput,
    pub repeat_label: Option<String>,
    pub repeat_error: String,
    pub password_feedback: PasswordFeedback,
    pub report_password_cancellation: bool,
    /// Keep the panel until the integration confirms it sent the answer.
    pub await_delivery: bool,
    #[cfg(feature = "rune-ui")]
    answer: Option<CredentialAnswer>,
    #[cfg(feature = "rune-ui")]
    sudo_review: Option<Scene>,
    pub sudo_auth_mode: Option<keyveil_core::SudoAuthMode>,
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
    unlock_on_success: bool,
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
    /// Model ID before adding localized provenance or status text.
    pub model_id: Option<String>,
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
    pub fn allows_sudo_password(&self) -> bool {
        self.sudo_auth_mode != Some(keyveil_core::SudoAuthMode::Yubikey)
    }

    /// The protected presenter requests input only after sudo calls AskPass.
    #[cfg(feature = "rune-ui")]
    pub fn begin_sudo_password(&mut self) -> bool {
        if !self.allows_sudo_password()
            || self.closed
            || self.hidden
            || self.output_lost
            || self.command.is_empty()
            || !matches!(self.scene, Scene::Agent | Scene::Countdown)
        {
            return false;
        }
        self.sudo_review = Some(self.scene);
        self.scene = Scene::Secret;
        self.secret_label = if self.japanese {
            "sudo の認証情報"
        } else {
            "sudo credentials"
        }
        .into();
        true
    }

    /// Withdraw the prompt and any answer the presenter has not yet taken.
    #[cfg(feature = "rune-ui")]
    pub fn end_sudo_password(&mut self) {
        if let Some(review) = self.sudo_review.take() {
            self.scene = review;
            self.secret_label.clear();
            self.secret.clear_and_hide();
            self.answer = None;
            self.keyboard.clear();
            self.focused = false;
        }
    }

    #[cfg(feature = "rune-ui")]
    pub fn has_answer(&self) -> bool {
        self.answer.is_some()
    }

    #[cfg(feature = "rune-ui")]
    pub fn take_answer(&mut self) -> Option<CredentialAnswer> {
        self.answer.take()
    }

    #[cfg(feature = "rune-ui")]
    pub fn cancel_credential(&mut self) {
        let credential = matches!(self.scene, Scene::Secret | Scene::Confirm) && !self.closed;
        self.event(Event::Close);
        if self.scene == Scene::Information && !self.await_delivery {
            self.answer = Some(CredentialAnswer::Confirmed);
        } else if credential && (self.report_password_cancellation || self.sudo_review.is_some()) {
            self.answer = Some(CredentialAnswer::Cancelled);
        }
    }

    #[cfg(feature = "rune-ui")]
    pub fn submit_credential(&mut self) {
        if self.closed || self.collapsed || self.hidden || self.has_answer() {
            return;
        }
        if self.scene == Scene::Secret && self.repeat_label.is_some() {
            let same = self.secret.ct_eq(&self.repeat_secret);
            self.repeat_secret.clear_and_hide();
            if !same {
                self.secret.clear_and_hide();
                let error = if !self.repeat_error.is_empty() {
                    &self.repeat_error
                } else if self.japanese {
                    "入力が一致しません"
                } else {
                    "Entries do not match"
                };
                if !self.details.starts_with(error) {
                    self.details.insert_str(0, &format!("{error}\n"));
                }
                return;
            }
        }
        self.answer = match self.scene {
            Scene::Secret => Some(CredentialAnswer::Secret(self.secret.take_secret())),
            Scene::Confirm => Some(CredentialAnswer::Confirmed),
            _ => return,
        };
        self.secret.clear_and_hide();
        self.pin_notice = None;
        self.keyboard.clear();
        if self.sudo_review.is_some() {
            // Keep the command visible until the presenter settles the prompt.
            return;
        }
        if self.await_delivery || (self.operation.is_some() && self.scene == Scene::Secret) {
            self.scene = Scene::Running;
            self.focused = false;
            self.details.clear();
            self.secret_label.clear();
            self.heading = Some(
                match (self.operation, self.japanese) {
                    (None, true) => "送信中",
                    (None, false) => "Sending",
                    (Some(CredentialOperation::Gpg), true) => "GnuPG · 署名中",
                    (Some(CredentialOperation::Gpg), false) => "GnuPG · Signing",
                    (Some(CredentialOperation::Ssh), true) => "SSH · 接続中",
                    (Some(CredentialOperation::Ssh), false) => "SSH · Connecting",
                    (Some(CredentialOperation::SshSign), true) => "SSH · 署名中",
                    (Some(CredentialOperation::SshSign), false) => "SSH · Signing",
                    (Some(CredentialOperation::Age), true) => "age · 処理中",
                    (Some(CredentialOperation::Age), false) => "age · Processing",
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
    pub fn presentation_gate(&self) -> PresentationGate {
        PresentationGate::new(self.presentation_owner, self.presentation)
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
        let mut state = Self::new(Scene::Running);
        state.theme = theme;
        state.japanese = japanese;
        state.operation = Some(operation);
        state.finish_operation();
        state
    }

    pub fn wait_for_touch(&mut self) {
        if self.closed || self.scene != Scene::Running {
            return;
        }
        let heading = match (self.operation, self.japanese) {
            (Some(CredentialOperation::Gpg), true) => "OpenPGP · タッチ待ちの可能性",
            (Some(CredentialOperation::Gpg), false) => "OpenPGP · Touch may be required",
            (Some(CredentialOperation::SshSign), true) => "SSH · キーにタッチ",
            (Some(CredentialOperation::SshSign), false) => "SSH · Touch your security key",
            (Some(CredentialOperation::Age), true) => "age · キーにタッチ",
            (Some(CredentialOperation::Age), false) => "age · Touch your security key",
            _ => return,
        };
        self.scene = Scene::Touch;
        self.heading = Some(heading.into());
    }

    /// The integration completed its part, independently of the caller's result.
    pub fn acknowledge(&mut self, source: &str) {
        if self.closed || !matches!(self.scene, Scene::Running | Scene::Touch) {
            return;
        }
        self.scene = Scene::Acknowledged;
        self.heading = Some(format!("{source} · {}", self.label()));
    }

    pub fn finish_operation(&mut self) {
        if self.closed {
            return;
        }
        let Some(operation) = self.operation else {
            return;
        };
        self.heading = Some(
            match (operation, self.japanese) {
                // Ending a card operation does not confirm that age decrypted the file.
                (CredentialOperation::Age, _) => return self.acknowledge("age"),
                (CredentialOperation::Gpg, true) => "GnuPG · 署名完了",
                (CredentialOperation::Gpg, false) => "GnuPG · Signed",
                (CredentialOperation::Ssh, true) => "SSH · 接続完了",
                (CredentialOperation::Ssh, false) => "SSH · Connected",
                (CredentialOperation::SshSign, true) => "SSH · 署名完了",
                (CredentialOperation::SshSign, false) => "SSH · Signed",
            }
            .into(),
        );
        self.scene = Scene::Success;
    }

    pub fn new(scene: Scene) -> Self {
        // The state can move between Rune surfaces while callbacks are in flight.
        static OWNER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            permit: None,
            presentation_owner: OWNER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            scene,
            #[cfg(feature = "rune-ui")]
            keyboard: Default::default(),
            #[cfg(feature = "rune-ui")]
            secret: rune::SecretInput::empty(),
            #[cfg(feature = "rune-ui")]
            repeat_secret: rune::SecretInput::empty(),
            repeat_label: None,
            repeat_error: String::new(),
            password_feedback: PasswordFeedback::Masked,
            report_password_cancellation: false,
            await_delivery: false,
            #[cfg(feature = "rune-ui")]
            answer: None,
            #[cfg(feature = "rune-ui")]
            sudo_review: None,
            sudo_auth_mode: None,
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
            unlock_on_success: false,
            details: String::new(),
            directory: None,
            git: None,
            secret_label: String::new(),
            pin_notice: None,
            confirm_label: String::new(),
            cancel_label: String::new(),
            operation: None,
            sources: None,
            model_id: None,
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
            self.repeat_secret.clear_and_hide();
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
                        self.repeat_secret.clear_and_hide();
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
    fn auto_close_after(&self) -> Option<f64> {
        match self.scene {
            Scene::Acknowledged => Some(1.),
            Scene::Success => Some(SUCCESS_DURATION),
            Scene::Unknown => Some(PROBLEM_DURATION),
            // PIN lockouts and other credential errors require dismissal.
            Scene::Error if !self.command.is_empty() => Some(PROBLEM_DURATION),
            _ => None,
        }
    }
    fn auto_close_due(&self) -> bool {
        self.auto_close_after()
            .is_some_and(|end| self.elapsed_seconds >= end)
    }
    pub fn tick(&mut self, now: f64) {
        if self.sources.is_none()
            && self.command.is_empty()
            && matches!(self.scene, Scene::Secret | Scene::Confirm)
            && self.operation != Some(CredentialOperation::Ssh)
        {
            self.unlock_on_success = true;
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
        if self.auto_close_due() {
            self.event(Event::Close);
        }
    }
    pub fn label(&self) -> &'static str {
        let completed = if self.japanese { "完了" } else { "Completed" };
        match (self.scene, self.japanese) {
            (Scene::Touch, _) if self.touch.shows_check() => completed,
            (Scene::Touch, true) => "キーにタッチ",
            (Scene::Touch, false) => "Touch your security key",
            (Scene::Agent, true) => "エージェント不明 · モデル不明",
            (Scene::Agent, false) => "Unknown agent · Unknown model",
            (Scene::Secret, true) => "秘密入力のプレビュー",
            (Scene::Secret, false) => "Secret input preview",
            (Scene::Information, true) => "案内",
            (Scene::Information, false) => "Information",
            (Scene::Confirm, true) => "確認のプレビュー",
            (Scene::Confirm, false) => "Confirmation preview",
            (Scene::Countdown, true) => "実行まで",
            (Scene::Countdown, false) => "Starting in",
            (Scene::Running, true) => "実行中",
            (Scene::Running, false) => "Running",
            (Scene::Acknowledged | Scene::Success, _) => completed,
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
        self.accept(request, generation, timestamp.is_some())
    }

    #[cfg(feature = "rune-ui")]
    pub fn confirm_frame(&mut self, state: &OverlayState, outcome: ui::PresentedOutcome) -> bool {
        let visible = match state.scene {
            Scene::Agent | Scene::Countdown => ui::command_visible(state),
            Scene::Confirm => ui::input_ready(state),
            _ => false,
        };
        visible
            && self.accept(
                state.presentation_owner,
                state.presentation,
                outcome.presented_at().is_some(),
            )
    }

    fn accept(&mut self, request: u64, generation: u64, timestamped: bool) -> bool {
        if self.active && self.request == request && self.generation == generation && timestamped {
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
