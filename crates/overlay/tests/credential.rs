#![cfg(feature = "rune-ui")]
use keyveil_overlay::{CredentialAnswer, Event, OverlayState, Scene, ui};

fn runtime(scene: Scene) -> rune::Runtime<OverlayState> {
    let mut state = OverlayState::new(scene);
    state.theme.animation = false;
    rune::Runtime::new(
        state,
        ui::view,
        ui::OVERLAY_SIZE,
        rune::Env {
            system_dark: true,
            scale: 1.,
        },
    )
}

#[test]
fn only_enter_in_selected_secret_field_submits_once() {
    let mut rt = runtime(Scene::Secret);
    rt.state.secret = rune::SecretInput::new("dummy");
    rt.frame(0.);
    rt.key(rune::KeyEvent::from(rune::Key::Enter));
    rt.frame(0.04);
    assert!(!rt.state.closed);
    let (x, y) = rt.find("secret").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.06);
    rt.key(rune::KeyEvent::from(rune::Key::Enter));
    rt.frame(0.08);
    assert!(rt.state.closed);
    assert!(rt.state.secret.is_empty());
    let Some(CredentialAnswer::Secret(answer)) = rt.state.take_answer() else {
        panic!("missing answer")
    };
    answer.expose_secret(|v| assert_eq!(v, "dummy"));
    assert!(rt.state.take_answer().is_none());
}

#[test]
fn confirmation_requires_ok_and_cancellation_clears_pending_answer() {
    let mut rt = runtime(Scene::Confirm);
    rt.frame(0.);
    rt.key(rune::KeyEvent::from(rune::Key::Enter));
    rt.frame(0.04);
    assert!(rt.state.take_answer().is_none());
    let (x, y) = rt.find("OK").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.06);
    assert!(matches!(
        rt.state.take_answer(),
        Some(CredentialAnswer::Confirmed)
    ));
    assert!(rt.state.closed);
    let mut state = OverlayState::new(Scene::Secret);
    state.secret = rune::SecretInput::new("discard");
    state.submit_credential();
    state.event(Event::Close);
    assert!(state.take_answer().is_none());
}

#[test]
fn collapse_and_escape_discard_input_without_answer() {
    for event in [Event::Close, Event::Escape, Event::ToggleCollapse] {
        let mut state = OverlayState::new(Scene::Secret);
        state.focused = true;
        state.secret = rune::SecretInput::new("discard");
        state.event(event);
        assert!(state.secret.is_empty());
        assert!(state.take_answer().is_none());
    }
}

#[test]
fn description_and_controls_fit_inside_the_overlay() {
    for scene in [Scene::Secret, Scene::Confirm] {
        let mut rt = runtime(scene);
        rt.state.details = "Long context ".repeat(100);
        rt.frame(0.);
        let (_, y) = rt
            .find(if scene == Scene::Secret {
                "secret"
            } else {
                "OK"
            })
            .unwrap();
        assert!(y > 170. && y < ui::OVERLAY_SIZE.1 - 30., "{y}");
    }
}
