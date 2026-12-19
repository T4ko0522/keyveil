use keyveil_overlay::*;
#[test]
fn waiting_disappearance_never_confirms_touch() {
    let mut ui = OverlayState::new(Scene::Touch);
    ui.event(Event::WaitEnded);
    assert_eq!(ui.touch, Touch::Unknown);
}
#[test]
fn manual_collapse_preserves_scene_and_drops_focus() {
    let mut ui = OverlayState::new(Scene::Secret);
    ui.focused = true;
    ui.event(Event::ToggleCollapse);
    assert!(ui.collapsed);
    assert!(!ui.focused);
    assert_eq!(ui.scene, Scene::Secret);
}
#[test]
fn escape_requires_own_focus() {
    let mut ui = OverlayState::new(Scene::Touch);
    ui.event(Event::Escape);
    assert!(!ui.closed);
    ui.focused = true;
    ui.event(Event::Escape);
    assert!(ui.closed);
}
#[test]
fn presentation_rejects_old_missing_or_cancelled_frame() {
    let mut gate = PresentationGate::new(7, 2);
    assert!(!gate.confirm(7, 1, Some(3)));
    assert!(!gate.confirm(7, 2, None));
    assert!(gate.confirm(7, 2, Some(3)));
    assert!(!gate.confirm(7, 2, Some(4)));
    let mut gate = PresentationGate::new(8, 1);
    gate.revoke();
    assert!(!gate.confirm(8, 1, Some(3)));
}
#[cfg(feature = "rune-ui")]
#[test]
fn secret_is_erased_on_collapse_and_close() {
    let mut state = OverlayState::new(Scene::Secret);
    state.secret = rune::SecretInput::new("dummy-preview-value");
    state.event(Event::ToggleCollapse);
    assert!(state.secret.is_empty());
    state.secret = rune::SecretInput::new("another-dummy");
    state.event(Event::Close);
    assert!(state.secret.is_empty());
}
#[cfg(feature = "rune-ui")]
#[test]
fn close_button_is_interactive_and_background_does_not_close() {
    let mut runtime = rune::Runtime::new(
        OverlayState::new(Scene::Touch),
        ui::view,
        ui::OVERLAY_SIZE,
        rune::Env {
            system_dark: true,
            scale: 1.,
        },
    );
    runtime.frame(0.);
    for _ in 0..120 {
        runtime.frame(1. / 60.);
    }
    runtime.pointer_down(100., 200.);
    runtime.pointer_up(100., 200.);
    assert!(!runtime.state.closed);
    let (x, y) = runtime.find("×").expect("close button");
    runtime.pointer_down(x, y);
    runtime.pointer_up(x, y);
    runtime.frame(1. / 60.);
    assert!(runtime.state.closed);
}
#[cfg(feature = "rune-ui")]
#[test]
fn long_details_only_capture_scroll_after_explicit_selection() {
    let mut state = OverlayState::new(Scene::Agent);
    state.details = "argument with spaces and 日本語\n".repeat(30);
    state.theme.animation = false;
    let mut runtime = rune::Runtime::new(
        state,
        ui::view,
        ui::OVERLAY_SIZE,
        rune::Env {
            system_dark: true,
            scale: 1.,
        },
    );
    runtime.frame(0.);
    assert!(runtime.scroll_offset_f64("details").is_none());
    let (x, y) = runtime.find("+").unwrap();
    runtime.pointer_down(x, y);
    runtime.pointer_up(x, y);
    runtime.frame(1. / 60.);
    assert!(runtime.state.details_open);
    assert!(
        runtime
            .scroll_max_f64("details")
            .is_some_and(|(_, y)| y > 0.)
    );
}
#[test]
fn clock_counts_down_tracks_runtime_and_closes_confirmed_success() {
    let mut countdown = OverlayState::new(Scene::Countdown);
    countdown.tick(1.);
    assert_eq!(countdown.countdown, 2);
    countdown.tick(3.);
    assert_eq!(countdown.countdown, 0);
    let mut running = OverlayState::new(Scene::Running);
    running.tick(1.);
    running.tick(3.);
    assert_eq!(running.elapsed_seconds, 3.);
    assert!(!running.closed);
    let mut success = OverlayState::new(Scene::Success);
    success.tick(1.);
    assert!(!success.closed);
    success.tick(1.5);
    assert!(success.closed);
    let mut unknown = OverlayState::new(Scene::Unknown);
    unknown.tick(100.);
    assert!(!unknown.closed);
}
#[test]
fn confirmed_touch_crossfades_on_consecutive_frames() {
    let mut state = OverlayState::new(Scene::Touch);
    state.event(Event::TouchConfirmed);
    state.tick(0.);
    assert_eq!(state.touch_progress, 0.);
    state.tick(0.1);
    assert!(state.touch_progress > 0. && state.touch_progress < 1.);
    state.tick(0.2);
    assert_eq!(state.touch_progress, 1.);
    let mut state = OverlayState::new(Scene::Touch);
    state.theme.animation = false;
    state.event(Event::TouchConfirmed);
    state.tick(0.);
    assert_eq!(state.touch_progress, 1.);
}
#[cfg(feature = "rune-ui")]
#[test]
fn closed_success_has_no_controls() {
    let mut state = OverlayState::new(Scene::Success);
    state.tick(1.5);
    assert!(state.closed);
    let mut runtime = rune::Runtime::new(
        state,
        ui::view,
        ui::OVERLAY_SIZE,
        rune::Env {
            system_dark: true,
            scale: 1.,
        },
    );
    runtime.frame(0.);
    assert!(runtime.find("×").is_none());
}
#[cfg(feature = "rune-ui")]
#[test]
fn secret_preview_has_room_and_empty_details_hide_the_button() {
    let mut state = OverlayState::new(Scene::Secret);
    state.theme.animation = false;
    let mut runtime = rune::Runtime::new(
        state,
        ui::view,
        ui::OVERLAY_SIZE,
        rune::Env {
            system_dark: true,
            scale: 1.,
        },
    );
    runtime.frame(0.);
    assert!(runtime.find("+").is_none());
    let (_, y) = runtime.find("secret").unwrap();
    assert!(y > 65. && y < 160.);
}
#[cfg(feature = "rune-ui")]
#[test]
fn long_heading_preserves_close_button_in_viewport() {
    let mut state = OverlayState::new(Scene::Agent);
    state.heading = Some("長いモデル名".repeat(100));
    state.theme.animation = false;
    let mut runtime = rune::Runtime::new(
        state,
        ui::view,
        ui::OVERLAY_SIZE,
        rune::Env {
            system_dark: true,
            scale: 1.,
        },
    );
    runtime.frame(0.);
    let (x, y) = runtime.find("×").unwrap();
    assert!(x > 500. && x < ui::OVERLAY_SIZE.0);
    assert!(y < 80.);
}

#[test]
fn confirmed_touch_no_longer_prompts_for_another_touch() {
    let mut state = OverlayState::new(Scene::Touch);
    state.event(Event::TouchConfirmed);
    assert_eq!(state.label(), "タッチを確認");
    state.japanese = false;
    assert_eq!(state.label(), "Touch detected");
    state.event(Event::WaitEnded);
    assert_eq!(state.label(), "Touch detected");
}

#[cfg(feature = "rune-ui")]
#[test]
fn overlay_anchors_to_output_above_reserved_bar() {
    let spec = ui::overlay_spec();
    assert_eq!(spec.edge, rune::ScreenEdge::Top);
    assert_eq!(spec.margin, 0.);
    assert!(spec.size.0 >= 604. + 2. * 20., "expanded curves must fit");
    assert_eq!(spec.wayland_layer.layer, rune::WaylandLayer::Overlay);
    assert_eq!(
        spec.wayland_layer.exclusive_zone,
        rune::ExclusiveZone::Ignore
    );
}

#[cfg(feature = "rune-ui")]
#[test]
fn header_stays_centered_in_top_bar_when_collapsed() {
    for collapsed in [false, true] {
        let mut state = OverlayState::new(Scene::Agent);
        state.collapsed = collapsed;
        state.theme.animation = false;
        let mut runtime = rune::Runtime::new(
            state,
            ui::view,
            ui::OVERLAY_SIZE,
            rune::Env {
                system_dark: true,
                scale: 1.,
            },
        );
        runtime.frame(0.);
        let (_, y) = runtime.find("×").unwrap();
        assert!((y - 20.).abs() < 1., "button center at {y}");
    }
}

#[test]
fn default_notch_blocks_underlying_bar_content() {
    assert_eq!(
        OverlayState::new(Scene::Touch).theme.background,
        [0., 0., 0., 1.]
    );
}

#[cfg(feature = "rune-ui")]
#[test]
fn loads_ui_and_code_fonts_in_order() {
    let fonts = ui::fonts().unwrap();
    let expected: Vec<_> = ["KEYVEIL_FONT", "KEYVEIL_CODE_FONT"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|path| std::fs::read(path).unwrap())
        .collect();
    assert_eq!(fonts.len(), expected.len());
    for (font, expected) in fonts.iter().zip(expected) {
        assert!(*font == expected);
    }
}
