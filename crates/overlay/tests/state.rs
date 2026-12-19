use keyveil_overlay::*;

#[cfg(feature = "rune-ui")]
#[test]
fn interactive_overlays_prepare_the_layer_before_enabling_keyboard_input() {
    for scene in [Scene::Running, Scene::Success] {
        let options = ui::overlay_spec(scene).options;
        assert_eq!(options.keys, rune::KeyPolicy::None);
        assert_eq!(options.input, rune::OverlayInput::Regions);
    }
    for scene in [Scene::Touch, Scene::Agent, Scene::Secret, Scene::Confirm] {
        assert!(ui::overlay_spec(scene).options.prewarm);
        assert_eq!(
            ui::overlay_spec(scene).options.keys,
            rune::KeyPolicy::OnDemand
        );
    }
}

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
fn escape_delivered_to_the_surface_closes_without_a_focused_field() {
    let mut rt = rune::Runtime::new(
        OverlayState::new(Scene::Touch),
        ui::view,
        ui::OVERLAY_SIZE,
        rune::Env {
            system_dark: true,
            scale: 1.,
        },
    );
    rt.frame(0.);
    assert!(!rt.state.focused);
    rt.key(rune::KeyEvent::from(rune::Key::Enter));
    rt.frame(1. / 60.);
    assert!(!rt.state.closed);
    assert_eq!(rt.state.touch, Touch::Waiting);
    rt.key(rune::KeyEvent::from(rune::Key::Escape));
    rt.frame(1. / 60.);
    assert!(rt.state.closed);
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
    runtime.poll = Some(ui::poll);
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
    assert!(state.touch_progress < 1.);
    state.tick(0.32);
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
    let spec = ui::overlay_spec(Scene::Agent);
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
fn command_expands_independently_and_scrolls_only_on_demand() {
    let mut state = OverlayState::new(Scene::Agent);
    state.theme.animation = false;
    state.command = format!("sudo {}", "引数".repeat(300));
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
    assert!(rt.scroll_offset_f64("command").is_none());
    for icon in ["command-down", "command-up"] {
        let (x, y) = rt.find(icon).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
        if icon == "command-down" {
            assert!(rt.scroll_max_f64("command").is_some_and(|(_, y)| y > 0.));
            assert!(!rt.state.details_open);
        }
    }
    assert!(rt.scroll_offset_f64("command").is_none());
    assert_eq!(rt.state.command, format!("sudo {}", "引数".repeat(300)));
}

#[cfg(feature = "rune-ui")]
#[test]
fn short_command_needs_no_expansion() {
    let mut state = OverlayState::new(Scene::Agent);
    state.command = "sudo -k -- /bin/true".into();
    let mut rt = rune::Runtime::new(
        state,
        ui::view,
        ui::OVERLAY_SIZE,
        rune::Env {
            system_dark: true,
            scale: 1.,
        },
    );
    rt.frame(1. / 60.);
    assert!(rt.find("command-down").is_none());
    assert!(rt.find("command").is_some());
}

#[cfg(feature = "rune-ui")]
#[test]
fn expanded_agent_shows_two_source_icons_on_one_line() {
    let mut state = OverlayState::new(Scene::Agent);
    state.details = "Preview".into();
    state.details_open = true;
    state.sources = Some((
        "Codex".repeat(30).as_str().into(),
        "OpenAI".repeat(30).as_str().into(),
    ));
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
    let (left, y) = rt.find("harness-icon").unwrap();
    let (right, other_y) = rt.find("provider-icon").unwrap();
    assert!(left < right && right < ui::OVERLAY_SIZE.0 - 40.);
    assert_eq!(y, other_y);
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

#[cfg(feature = "rune-ui")]
#[test]
fn source_names_stay_hidden_when_details_open() {
    let mut state = OverlayState::new(Scene::Agent);
    state.details = "Preview".into();
    state.sources = Some(("Codex".into(), "OpenAI".into()));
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
    for key in ["codex", "openai"] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    assert!(rt.find("harness-name").is_none());
    assert!(rt.find("provider-name").is_none());
    let (x, y) = rt.find("+").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1. / 60.);
    assert!(rt.state.details_open);
    assert!(rt.find("harness-name").is_none());
    assert!(rt.find("provider-name").is_none());
    for _ in 0..2 {
        let (h, hy) = rt.find("harness-icon").unwrap();
        let (p, py) = rt.find("provider-icon").unwrap();
        assert!((hy - 20.).abs() < 1. && (py - 20.).abs() < 1.);
        let (m, my) = rt.find("heading").unwrap();
        assert!(h < p && p < m && (my - py).abs() < 1.);
        let (x, y) = rt.find("^").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
    }
}

#[cfg(feature = "rune-ui")]
#[test]
fn source_logos_preserve_provenance_and_do_not_guess_the_provider() {
    for (harness, provider, left, right) in [
        ("claude", "Anthropic", "claudecode", "anthropic"),
        ("Gemini CLI", "Google", "geminicli", "google"),
        ("OpenCode", "ollama", "opencode", "ollama"),
        ("codex", "LM Studio", "codex", "lmstudio"),
        ("codex", "?", "codex", "provider-icon"),
    ] {
        let mut state = OverlayState::new(Scene::Agent);
        state.details = "Preview".into();
        state.sources = Some((
            SourceLabel {
                name: harness.into(),
                prefix: "申告 ",
            },
            provider.into(),
        ));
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
        for key in [left, right, "harness-source"] {
            assert!(rt.find(key).is_some(), "{key}");
        }
        assert!(rt.find("openai").is_none());
    }
}

#[cfg(feature = "rune-ui")]
#[test]
fn reduced_motion_shows_controls_on_the_first_frame() {
    let mut rt = rune::Runtime::new(
        OverlayState::new(Scene::Touch),
        ui::view,
        ui::OVERLAY_SIZE,
        rune::Env {
            system_dark: true,
            scale: 1.,
        },
    );
    rt.set_system_reduced_motion(true);
    rt.frame(0.);
    let (x, y) = rt.find("×").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1. / 60.);
    assert!(rt.state.closed);
}

#[cfg(feature = "rune-ui")]
#[test]
fn unlock_requires_a_padlock_and_confirmed_success_in_the_same_request() {
    let mut rt = rune::Runtime::new(
        OverlayState::new(Scene::Secret),
        ui::view,
        ui::OVERLAY_SIZE,
        rune::Env {
            system_dark: true,
            scale: 1.,
        },
    );
    rt.poll = Some(ui::poll);
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    rt.state.scene = Scene::Touch;
    rt.state.event(Event::TouchConfirmed);
    for scene in [Scene::Touch, Scene::Running, Scene::Success] {
        rt.state.scene = scene;
        for _ in 0..36 {
            rt.frame(1. / 60.);
        }
        assert_eq!(rt.find("unlock").is_some(), scene == Scene::Success);
    }
    for scene in [Scene::Success, Scene::Error, Scene::Unknown] {
        let mut s = OverlayState::new(scene);
        s.theme.animation = false;
        let mut rt = rune::Runtime::new(
            s,
            ui::view,
            ui::OVERLAY_SIZE,
            rune::Env {
                system_dark: true,
                scale: 1.,
            },
        );
        rt.frame(0.);
        assert!(rt.find("unlock").is_none());
    }
}
