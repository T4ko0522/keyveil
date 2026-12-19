#![cfg(feature = "rune-ui")]
use keyveil_overlay::{Event, OverlayState, Scene, ui};
#[test]
fn hover_preview_preserves_manual_collapse_and_never_allows_launch() {
    let mut state = OverlayState::new(Scene::Agent);
    state.command = "sudo /bin/true".into();
    state.event(Event::ToggleCollapse);
    state.event(Event::Hover(true));
    assert!(state.expanded() && !state.focused);
    assert!(!ui::command_visible(&state));
    state.event(Event::Hover(false));
    assert!(!state.expanded());
    state.event(Event::Hover(true));
    state.event(Event::Focus);
    state.event(Event::Hover(false));
    assert!(state.expanded() && !state.collapsed && !state.closed);
}

#[test]
fn leaving_a_hover_restores_compact_view_and_erases_input() {
    let mut state = OverlayState::new(Scene::Secret);
    state.theme.animation = false;
    state.event(Event::ToggleCollapse);
    let mut rt = rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
    rt.frame(0.);
    let (x, y) = rt.find("heading").unwrap();
    rt.pointer_move(x, y);
    rt.frame(0.02);
    assert!(rt.find("secret").is_some());
    assert!(!rt.state.focused);
    rt.state.secret = rune::SecretInput::new("test-only");
    rt.pointer_move(0., 280.);
    rt.frame(0.04);
    assert!(!rt.state.expanded());
    assert!(rt.state.secret.is_empty());
    assert!(rt.state.take_answer().is_none());
}
