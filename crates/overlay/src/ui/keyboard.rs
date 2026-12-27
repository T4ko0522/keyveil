//! Keyboard metadata only. No key values or input contents are inspected.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(crate) struct State {
    pub caps_lock: Option<bool>,
    pub layout: Option<String>,
    pub method: Option<InputMethod>,
}
impl State {
    pub fn label(&self) -> Option<String> {
        let layout = self
            .layout
            .as_ref()
            .filter(|s| !s.chars().any(char::is_control))
            .map(|s| match s.as_str() {
                "Japanese" if self.method.is_some() => "JP".to_owned(),
                _ => s.chars().take(24).collect::<String>(),
            });
        match (self.caps_lock, layout) {
            (Some(true), Some(name)) => Some(format!("Caps Lock · {name}")),
            (Some(true), None) => Some("Caps Lock".into()),
            (_, name) => name,
        }
    }
    /// Receives only authoritative modifier changes while this input has focus.
    pub fn observe(&mut self, input: &rune::PhysicalInput, modifiers: rune::KeyModifierState) {
        match input {
            rune::PhysicalInput::Modifiers(_) => self.caps_lock = Some(modifiers.caps_lock()),
            rune::PhysicalInput::FocusLost => self.caps_lock = None,
            _ => (),
        }
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}
// Fcitx reports the desktop input method, not the conversion mode of this secure field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InputMethod {
    Direct,
    Mozc,
}

impl InputMethod {
    fn from_id(id: &str) -> Option<Self> {
        match id {
            "mozc" => Some(Self::Mozc),
            id if id.starts_with("keyboard-") => Some(Self::Direct),
            _ => None,
        }
    }

    pub fn badge(self, japanese: bool) -> (&'static str, &'static str) {
        match self {
            Self::Mozc => ("あ", "Mozc"),
            Self::Direct => ("A", if japanese { "直接入力" } else { "Direct" }),
        }
    }
}

pub(super) struct Fcitx(zbus::Proxy<'static>);

impl Fcitx {
    const BUDGET: std::time::Duration = std::time::Duration::from_millis(150);

    pub fn connect() -> zbus::Result<Self> {
        keyveil_core::host::bus_with_timeout(Self::open(), Self::BUDGET)
    }

    async fn open() -> zbus::Result<Self> {
        let address = keyveil_core::host::local_bus(zbus::Address::session()?)?;
        let bus = zbus::connection::Builder::address(address)
            .method_timeout(Self::BUDGET)
            .build()
            .await?;
        zbus::Proxy::new_owned(
            bus,
            "org.fcitx.Fcitx5",
            "/controller",
            "org.fcitx.Fcitx.Controller1",
        )
        .await
        .map(Self)
    }

    pub fn current(&self) -> Option<InputMethod> {
        let query = self.0.call_with_flags(
            "CurrentInputMethod",
            zbus::proxy::MethodFlags::NO_AUTO_START,
            &(),
        );
        let id: String = keyveil_core::host::bus_with_timeout(query, Self::BUDGET).ok()??;
        InputMethod::from_id(&id)
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires a running Fcitx5 with Mozc or keyboard input"]
fn desktop_input_method_is_available() {
    assert!(Fcitx::connect().unwrap().current().is_some());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caps_lock_is_unknown_until_observed_and_clears_on_focus_loss() {
        let mut state = State::default();
        assert_eq!(state.caps_lock, None);
        state.observe(
            &rune::PhysicalInput::Modifiers(rune::Mods::default()),
            rune::KeyModifierState::default().with_caps_lock(true),
        );
        assert_eq!(state.caps_lock, Some(true));
        state.observe(
            &rune::PhysicalInput::Modifiers(rune::Mods::default()),
            rune::KeyModifierState::default(),
        );
        assert_eq!(state.caps_lock, Some(false));
        state.observe(
            &rune::PhysicalInput::FocusLost,
            rune::KeyModifierState::default().with_caps_lock(true),
        );
        assert_eq!(state.caps_lock, None);
    }
    #[test]
    fn clearing_the_request_discards_keyboard_metadata() {
        let mut state = State {
            caps_lock: Some(true),
            layout: Some("Japanese".into()),
            method: Some(InputMethod::Mozc),
        };
        state.clear();
        assert_eq!(state, State::default());
    }
}

#[cfg(test)]
#[test]
fn hidden_secret_discards_layout_and_caps() {
    use crate::{Event, OverlayState, Scene};
    let mut s = OverlayState::new(Scene::Secret);
    assert_eq!(s.keyboard.label(), None);
    s.keyboard.layout = Some("English".into());
    assert_eq!(s.keyboard.label().as_deref(), Some("English"));
    s.keyboard.layout = Some("Japanese".into());
    s.keyboard.caps_lock = Some(true);
    assert_eq!(s.keyboard.label().as_deref(), Some("Caps Lock · Japanese"));
    s.event(Event::Hidden(true));
    assert_eq!(s.keyboard.label(), None);
}

#[cfg(test)]
#[test]
fn modifier_changes_reach_the_focused_secret_input() {
    use crate::{OverlayState, Scene, ui};
    let mut state = OverlayState::new(Scene::Secret);
    state.theme.animation = false;
    state.secret = rune::SecretInput::new("dummy");
    let mut rt = rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
    rt.frame(0.);
    assert!(rt.find("keyboard").is_none());
    let (x, y) = rt.find("secret").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.02);
    for (enabled, time) in [(true, 0.04), (false, 0.06)] {
        rt.set_key_modifier_state(rune::KeyModifierState::default().with_caps_lock(enabled));
        rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::default()));
        rt.frame(time);
        assert_eq!(rt.state.keyboard.caps_lock, Some(enabled));
        assert_eq!(rt.find("keyboard").is_some(), enabled);
        assert!(!rt.state.secret.is_empty());
    }
}

#[cfg(test)]
#[test]
fn layout_sits_above_the_field_and_short_descriptions_shrink() {
    use crate::{OverlayState, Scene, ui};
    let mut state = OverlayState::new(Scene::Secret);
    state.theme.animation = false;
    state.keyboard.layout = Some("Japanese".into());
    state.keyboard.method = Some(InputMethod::Mozc);
    state.secret_label = "PIN".into();
    state.details = "Unlock card".into();
    let mut rt = rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
    rt.frame(0.);
    let (x, y) = rt.find("secret").unwrap();
    let (kx, ky) = rt.find("keyboard").unwrap();
    assert!(
        kx > x && (24.0..=46.).contains(&(y - ky)),
        "{kx} {ky} {x} {y}"
    );
    let (icon, _) = rt.find("input-method-icon").unwrap();
    let (method, _) = rt.find("input-method").unwrap();
    assert!(kx < icon && icon < method);
    assert!(y < 140., "{y}");
}

#[cfg(test)]
#[test]
fn input_method_changes_independently_of_the_japanese_layout() {
    let mut state = State {
        layout: Some("Japanese".into()),
        ..Default::default()
    };
    state.method = InputMethod::from_id("keyboard-jp");
    assert_eq!(state.method.unwrap().badge(true), ("A", "直接入力"));
    state.method = InputMethod::from_id("mozc");
    assert_eq!(state.method.unwrap().badge(true), ("あ", "Mozc"));
    assert_eq!(state.label().as_deref(), Some("JP"));
    assert_eq!(InputMethod::from_id("unknown"), None);
    assert_eq!(state.layout.as_deref(), Some("Japanese"));
    state.clear();
    assert_eq!(state.method, None);
}
