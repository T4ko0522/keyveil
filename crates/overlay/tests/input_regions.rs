#![cfg(feature = "rune-ui")]

use keyveil_overlay::{OverlayState, Scene, ui};

#[test]
fn wayland_can_target_controls_and_secret_input() {
    for (scene, key) in [
        (Scene::Touch, "collapse-toggle"),
        (Scene::Touch, "×"),
        (Scene::Agent, "details-text"),
        (Scene::Secret, "secret"),
        (Scene::Confirm, "OK"),
    ] {
        let mut state = OverlayState::new(scene);
        if scene == Scene::Agent {
            state.details = "test".into();
        }
        state.theme.animation = false;
        let mut rt = rune::Runtime::new(
            state,
            ui::view,
            ui::OVERLAY_SIZE,
            rune::Env {
                system_dark: true,
                scale: 1.,
            },
        );
        rt.frame(0.);
        let (x, y) = rt.find(key).expect("control must be visible");
        let inside = |x, y| {
            rt.hit_regions()
                .iter()
                .any(|&[l, t, r, b]| l <= x && x < r && t <= y && y < b)
        };
        assert!(inside(x, y), "{scene:?} {key} is outside the input region");
        assert!(
            !inside(1., 300.),
            "transparent area must remain pass-through"
        );
    }
}
