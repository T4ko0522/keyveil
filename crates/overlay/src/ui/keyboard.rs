//! Keyboard metadata only. No key values or input contents are inspected.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(crate) struct State {
    pub caps_lock: Option<bool>,
    pub layout: Option<String>,
}
impl State {
    pub fn label(&self) -> Option<String> {
        let layout = self
            .layout
            .as_ref()
            .filter(|s| !s.chars().any(char::is_control))
            .map(|s| s.chars().take(24).collect::<String>());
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
        self.caps_lock = None;
        self.layout = None;
    }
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
