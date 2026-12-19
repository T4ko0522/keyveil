//! UI state independent of authentication and native surfaces.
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
    Unknown,
}
#[derive(Clone, Copy, Debug)]
pub enum Event {
    ToggleCollapse,
    Escape,
    Close,
    TouchConfirmed,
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
pub struct OverlayState {
    #[cfg(feature = "rune-ui")]
    pub secret: rune::SecretInput,
    pub scene: Scene,
    pub touch: Touch,
    pub touch_progress: f32,
    pub collapsed: bool,
    pub focused: bool,
    pub closed: bool,
    pub japanese: bool,
    pub countdown: u8,
    pub elapsed_seconds: f64,
    last_tick: f64,
    #[cfg(feature = "rune-ui")]
    exit_started: Option<f64>,
    last_scene: Scene,
    had_padlock: bool,
    pub details: String,
    /// Harness and provider display names, including provenance when applicable.
    pub sources: Option<(SourceLabel, SourceLabel)>,
    pub command: String,
    pub command_open: bool,
    pub heading: Option<String>,
    pub theme: Theme,
}
impl OverlayState {
    pub fn new(scene: Scene) -> Self {
        Self {
            scene,
            #[cfg(feature = "rune-ui")]
            secret: rune::SecretInput::empty(),
            touch: Touch::Waiting,
            touch_progress: 0.,
            collapsed: false,
            focused: false,
            closed: false,
            japanese: true,
            countdown: 3,
            elapsed_seconds: 0.,
            last_tick: 0.,
            #[cfg(feature = "rune-ui")]
            exit_started: None,
            last_scene: scene,
            had_padlock: false,
            details: String::new(),
            sources: None,
            command: String::new(),
            command_open: false,
            heading: None,
            theme: Theme::default(),
        }
    }
    pub fn event(&mut self, event: Event) {
        #[cfg(feature = "rune-ui")]
        if matches!(event, Event::ToggleCollapse | Event::Close)
            || (matches!(event, Event::Escape) && self.focused)
        {
            self.secret.clear_and_hide();
        }
        match event {
            Event::ToggleCollapse => {
                self.collapsed = !self.collapsed;
                self.command_open = false;
                self.focused = false;
            }
            Event::Escape if self.focused => self.closed = true,
            Event::Close => self.closed = true,
            Event::TouchConfirmed => self.touch = Touch::Confirmed,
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
        if self.touch == Touch::Confirmed {
            self.touch_progress = if self.theme.animation {
                (self.touch_progress + delta as f32 / 0.32).min(1.)
            } else {
                1.
            };
        }
        if self.scene == Scene::Countdown {
            self.countdown = (3. - self.elapsed_seconds).ceil().max(0.) as u8;
        }
        if self.scene == Scene::Success && self.elapsed_seconds >= 1.5 {
            self.event(Event::Close);
        }
    }
    pub fn label(&self) -> &'static str {
        match (self.scene, self.japanese) {
            (Scene::Touch, true) if self.touch == Touch::Confirmed => "タッチを確認",
            (Scene::Touch, false) if self.touch == Touch::Confirmed => "Touch detected",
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
