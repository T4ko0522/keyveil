use keyveil_overlay::*;

#[cfg(feature = "rune-ui")]
#[test]
fn interactive_overlays_prepare_the_layer_before_enabling_keyboard_input() {
    for scene in [Scene::Running, Scene::Success] {
        let options = ui::overlay_spec(scene, &Theme::default()).options;
        assert_eq!(options.keys, rune::KeyPolicy::None);
        assert_eq!(options.input, rune::OverlayInput::Regions);
    }
    for scene in [Scene::Touch, Scene::Agent, Scene::Secret, Scene::Confirm] {
        assert!(ui::overlay_spec(scene, &Theme::default()).options.prewarm);
        assert_eq!(
            ui::overlay_spec(scene, &Theme::default()).options.keys,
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
fn presentation_acknowledges_only_the_same_visible_overlay_once() {
    let prompt = || {
        let mut state = OverlayState::new(Scene::Agent);
        state.command = "/bin/true".into();
        state.theme.animation = false;
        state
    };
    let mut state = prompt();
    let mut gate = state.presentation_gate();
    let frame = ui::PresentedOutcome::Presented(Some(std::time::Instant::now()));
    assert!(!gate.confirm_frame(&prompt(), frame));
    assert!(!gate.confirm_frame(&state, ui::PresentedOutcome::Presented(None)));
    assert!(gate.confirm_frame(&state, frame));
    assert!(!gate.confirm_frame(&state, frame));
    let mut old = state.presentation_gate();
    state.event(Event::ToggleCollapse);
    assert!(!old.confirm_frame(&state, frame));
    state.event(Event::ToggleCollapse);
    assert!(!old.confirm_frame(&state, frame));
    assert!(state.presentation_gate().confirm_frame(&state, frame));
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
fn command_details_fit_up_to_three_lines_then_scroll() {
    for (details, lines, overflow) in [
        ("one".to_owned(), 1., false),
        ("one\ntwo".to_owned(), 2., false),
        ("one\ntwo\nthree".to_owned(), 3., false),
        ("one\ntwo\nthree\nfour".to_owned(), 3., true),
        ("長い詳細文 ".repeat(150), 3., true),
    ] {
        let mut state = OverlayState::new(Scene::Agent);
        state.details = details;
        state.command = "sudo /bin/true".into();
        state.theme.animation = false;
        let mut rt =
            rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
        rt.frame(0.);
        assert!(rt.find("+").is_none());
        let details = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("details"))
            .unwrap();
        assert_eq!(details.rect[3], lines * (rt.state.theme.font_size + 4.));
        assert_eq!(
            rt.scroll_max_f64("details").is_some_and(|(_, y)| y > 0.),
            overflow
        );
        let (x, y) = rt.find("details").unwrap();
        let command = rt.find("command-block");
        rt.wheel(x, y, -40.);
        for _ in 0..30 {
            rt.frame(1. / 60.);
        }
        assert_eq!(
            rt.scroll_offset_f64("details").is_some_and(|(_, y)| y > 0.),
            overflow
        );
        assert_eq!(rt.find("command-block"), command);
    }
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
    let mut pin_warning = OverlayState::new(Scene::Error);
    pin_warning.tick(100.);
    assert!(!pin_warning.closed);
}

#[cfg(feature = "rune-ui")]
#[test]
fn agent_results_replace_logos_and_close_from_the_time_of_the_result() {
    for (scene, icon, duration) in [
        (Scene::Success, "SUCCESS", 1.5),
        (Scene::Error, "ERROR", 4.),
        (Scene::Unknown, "UNKNOWN", 4.),
    ] {
        for animation in [true, false] {
            let mut s = OverlayState::new(Scene::Running);
            s.theme.animation = animation;
            s.command = "sudo example".into();
            s.sources = Some(("codex".into(), "openai".into()));
            s.heading = Some("Model".into());
            let mut tx = rune::Tx::default();
            ui::poll(&mut s, 60., &mut tx);
            s.scene = scene;
            ui::poll(&mut s, 60., &mut tx);
            let mut tx = rune::Tx::default();
            ui::poll(&mut s, 61., &mut tx);
            let delay = duration - 1. - if animation { 0.22 } else { 0. };
            assert!(
                tx.wakes
                    .contains(&std::time::Duration::from_secs_f64(delay)),
                "{scene:?}"
            );
            ui::poll(&mut s, 60. + duration - 0.01, &mut tx);
            assert!(!s.closed);
            ui::poll(&mut s, 60. + duration, &mut tx);
            assert!(ui::finished(&s));
        }
        let mut s = OverlayState::new(scene);
        s.theme.animation = false;
        s.sources = Some(("codex".into(), "openai".into()));
        s.heading = Some("Model".into());
        s.command = "sudo example".into();
        let mut rt = rune::Runtime::new(s, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
        rt.frame(0.);
        assert!(rt.find(icon).is_some(), "{scene:?}");
        assert!(rt.find("agent-model").is_some());
    }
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
fn secret_preview_has_room_without_details() {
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
    assert!(runtime.find("details").is_none());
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
    assert_eq!(state.touch, Touch::Confirmed);
    assert_eq!(state.label(), "完了");
    state.japanese = false;
    assert_eq!(state.label(), "Completed");
    state.event(Event::WaitEnded);
    assert_eq!(state.touch, Touch::Confirmed);
    assert_eq!(state.label(), "Completed");
}

#[cfg(feature = "rune-ui")]
#[test]
fn overlay_anchors_to_output_above_reserved_bar() {
    let spec = ui::overlay_spec(Scene::Agent, &Theme::default());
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
        let (close_x, y) = runtime.find("×").unwrap();
        assert!((y - 20.).abs() < 1., "button center at {y}");
        let (x, cy) = runtime.find("collapse-toggle").unwrap();
        assert_eq!((close_x - x, cy), (44., y));
        assert_eq!(runtime.find("collapse-line"), Some((x, cy)));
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
    for expanded in [true, false] {
        let (x, y) = rt.find("command-toggle").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
        assert_eq!(rt.state.command_open, expanded);
        if expanded {
            assert!(rt.scroll_max_f64("command").is_some_and(|(_, y)| y > 0.));
            assert!(rt.scroll_offset_f64("details").is_none());
        }
    }
    assert!(rt.scroll_offset_f64("command").is_none());
    assert_eq!(rt.state.command, format!("sudo {}", "引数".repeat(300)));
}

#[cfg(feature = "rune-ui")]
#[test]
fn short_command_needs_no_expansion() {
    let mut state = OverlayState::new(Scene::Agent);
    state.details = "模擬要求\nメッセージを表示\n/tmp".into();
    state.theme.animation = false;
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
    assert!(rt.find("command-toggle").is_none());
    assert!(rt.find("command").is_some());
    let ([_, top, _, _], _) = rt.presented("command-block").unwrap();
    assert_eq!(top, 97.);
}

#[cfg(feature = "rune-ui")]
#[test]
fn expanded_agent_shows_two_source_icons_on_one_line() {
    let mut state = OverlayState::new(Scene::Agent);
    state.details = "Preview".into();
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
    assert_eq!(ui::FONT_FAMILIES, ("IBM Plex Sans JP", "OpenMono"));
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
fn source_names_stay_hidden_when_collapsed_and_expanded() {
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
    for _ in 0..2 {
        assert!(rt.find("harness-name").is_none());
        assert!(rt.find("provider-name").is_none());
        let (h, hy) = rt.find("harness-icon").unwrap();
        let (p, py) = rt.find("provider-icon").unwrap();
        assert!((hy - 20.).abs() < 1. && (py - 20.).abs() < 1.);
        let (m, my) = rt.find("heading").unwrap();
        assert!(h < p && p < m && (my - py).abs() < 1.);
        let (x, y) = rt.find("collapse-toggle").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
    }
}

#[cfg(feature = "rune-ui")]
#[test]
fn opencode_shows_harness_then_model_brand() {
    for (id, brand) in [
        ("deepseek-v4.1-flash-free", "deepseek"),
        ("kimi-k2.5-free", "kimi-color"),
    ] {
        let mut state = OverlayState::new(Scene::Agent);
        state.sources = Some(("OpenCode".into(), "opencode".into()));
        state.model_id = Some(id.into());
        state.heading = Some(format!("申告 {id}"));
        state.theme.animation = false;
        let mut rt =
            rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
        rt.frame(0.);
        let (left, _) = rt.find("opencode").unwrap();
        let (right, _) = rt.find(brand).unwrap();
        assert!(left < right);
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

#[cfg(feature = "rune-ui")]
#[test]
fn native_regions_follow_visible_controls() {
    let mut state = OverlayState::new(Scene::Agent);
    state.details = "test".repeat(100);
    state.command = "sudo printf ".repeat(50);
    let mut rt = rune::Runtime::new(
        state,
        ui::view,
        ui::OVERLAY_SIZE,
        rune::Env {
            system_dark: true,
            scale: 1.,
        },
    );
    rt.poll = Some(ui::poll);
    let inside = |regions: &[[f32; 4]], (x, y)| {
        regions
            .iter()
            .any(|&[l, t, r, b]| l <= x && x < r && t <= y && y < b)
    };
    for key in [
        "command-toggle",
        "command-toggle",
        "collapse-toggle",
        "collapse-toggle",
        "×",
    ] {
        for _ in 0..90 {
            rt.frame(1. / 60.);
        }
        let pos = rt.find(key).unwrap();
        assert!(
            inside(rt.hit_regions(), pos),
            "{key} at {pos:?} outside {:?}",
            rt.hit_regions()
        );
        // The compact header is the hover target. Outside the capsule, clicks pass through.
        assert!(inside(rt.hit_regions(), (322., 20.)));
        if rt.state.collapsed {
            assert!(!inside(rt.hit_regions(), (42., 20.)));
        }
        assert!(!inside(rt.hit_regions(), (1., 300.)));
        for area in ["details-text", "command-text", "command-copy"] {
            if let Some(center) = rt.find(area) {
                assert!(inside(rt.hit_regions(), center), "{area}");
            }
        }
        let collapsed = rt.state.collapsed;
        rt.pointer_down(pos.0, pos.1);
        rt.pointer_up(pos.0, pos.1);
        rt.frame(1. / 60.);
        if key == "collapse-toggle" {
            assert_ne!(collapsed, rt.state.collapsed);
        }
    }
    assert!(rt.state.closed);
}

#[cfg(feature = "rune-ui")]
#[test]
fn configured_width_and_font_size_reach_the_overlay() {
    for (width, font_size) in [(380., 20.), (604., 8.), (800., 12.), (1200., 8.)] {
        let mut state = OverlayState::new(Scene::Agent);
        state.theme.animation = false;
        state.theme.width = width;
        state.theme.font_size = font_size;
        state.details = "one\ntwo\nthree".into();
        state.command = "W".repeat(48);
        let size = ui::overlay_spec(state.scene, &state.theme).size;
        assert_eq!(size.0, width + 40.);
        let mut rt = rune::Runtime::new(
            state,
            ui::view,
            size,
            rune::Env {
                system_dark: true,
                scale: 1.,
            },
        );
        rt.frame(0.);
        assert_eq!(rt.find("×").unwrap().0, width - 16.);
        let ([_, top, _, height], _) = rt.presented("command-block").unwrap();
        assert_eq!(top, 52. + 3. * (font_size + 4.));
        let ([_, copy_top, _, side], _) = rt.presented("command-copy").unwrap();
        let inset = copy_top - top;
        assert!((3.0..=6.0).contains(&inset), "button inset {inset}");
        assert_eq!(height, side + 2. * inset);
        assert_eq!(rt.find("command-toggle").is_some(), width == 380.);
    }
}

#[cfg(feature = "rune-ui")]
#[test]
fn command_buttons_scale_together_and_keep_the_toggle_on_the_right() {
    let mut previous = 0.;
    for (width, font) in [(380., 8.), (604., 11.), (800., 16.), (1200., 20.)] {
        let mut state = OverlayState::new(Scene::Agent);
        state.theme.width = width;
        state.theme.font_size = font;
        state.theme.animation = false;
        state.sources = Some(("codex".into(), "openai".into()));
        state.command = "sudo printf ".repeat(60);
        let size = ui::overlay_size(&state.theme);
        let mut rt = rune::Runtime::new(state, ui::view, size, rune::Env::new(true, 1.));
        rt.frame(0.);
        let harness = rt.find("harness-icon").unwrap();
        let mut side = 0.;
        for expanded in [false, true, false] {
            assert_eq!(rt.state.command_open, expanded);
            let rect = |key| {
                rt.elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap()
                    .rect
            };
            let copy = rect("command-copy");
            let (x, y) = rt.find("command-chevron").unwrap();
            assert!(copy[0] + copy[2] < x);
            let toggle = rect("command-toggle");
            assert_eq!(&copy[1..], &toggle[1..]);
            assert!(copy[2] > previous && copy[2] <= 40.);
            assert_eq!(rt.find("harness-icon").unwrap(), harness);
            assert_eq!(
                rt.elements()
                    .iter()
                    .filter(|e| e.key.as_deref() == Some("codex"))
                    .count(),
                1
            );
            side = copy[2];
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1. / 60.);
        }
        previous = side;
    }
}

#[cfg(feature = "rune-ui")]
#[test]
fn command_arrow_pixels_reverse_after_click_with_harness_present() {
    use rune::render::cpu_boot;
    let mut state = OverlayState::new(Scene::Error);
    state.sources = Some(("codex".into(), "?".into()));
    state.command = "sudo printf ".repeat(30);
    state.details = "one\ntwo\nthree".into();
    let mut rt = rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
    rt.poll = Some(ui::poll);
    let (w, h) = (ui::OVERLAY_SIZE.0 as u32, ui::OVERLAY_SIZE.1 as u32);
    for expanded in [false, true, false] {
        for _ in 0..75 {
            rt.frame(1. / 60.);
        }
        let (x, y) = rt.find("command-toggle").unwrap();
        let scene =
            cpu_boot::Scene::new(&rt.instances, &rt.text.atlas, &rt.images, (w, h), [0.; 4]);
        let mut buf = vec![0; (w * h * 4) as usize];
        cpu_boot::paint(&scene, &mut cpu_boot::Target::new(&mut buf, w, h), 1).unwrap();
        let mut sums = [0usize; 2];
        let mut counts = [0usize; 2];
        // Compare the average y of the tip with the two outer arms.
        for row in 0..16 {
            for col in 0..16 {
                let i = ((y as usize + row - 8) * w as usize + x as usize + col - 8) * 4;
                if buf[i..i + 3].iter().any(|&v| v > 120) {
                    let zone = usize::from(!(6..10).contains(&col));
                    sums[zone] += row;
                    counts[zone] += 1;
                }
            }
        }
        assert!(counts.iter().all(|&n| n > 0));
        assert!((8..60).contains(&counts.iter().sum::<usize>()));
        assert_eq!(sums[0] * counts[1] < sums[1] * counts[0], expanded);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
}

#[cfg(feature = "rune-ui")]
#[test]
fn heading_keeps_the_full_english_touch_prompt_when_it_fits() {
    let mut state = OverlayState::new(Scene::Touch);
    state.japanese = false;
    state.theme.animation = false;
    let mut rt = rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
    rt.frame(0.);
    let heading = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("heading-Touch-Waiting"))
        .unwrap();
    assert_eq!(heading.text.as_deref(), Some("Touch your security key"));
    assert!(
        rune::text::measure(
            rt.state.label(),
            &[],
            rune::TextStyle::new(rt.state.theme.font_size, 500.),
            None
        )
        .0 <= heading.rect[2]
    );
}

#[cfg(feature = "rune-ui")]
#[test]
fn agent_failure_keeps_model_and_shows_status_in_both_layouts() {
    for (japanese, label) in [(false, "Failed"), (true, "失敗")] {
        let mut state = OverlayState::new(Scene::Agent);
        state.japanese = japanese;
        state.theme.animation = false;
        state.sources = Some(("codex".into(), "openai".into()));
        state.heading = Some("gpt-6.3-astra".into());
        let mut rt =
            rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
        rt.frame(0.);
        assert!(rt.find("agent-failure").is_none());
        rt.state.scene = Scene::Error;
        for collapsed in [false, true] {
            rt.state.collapsed = collapsed;
            rt.invalidate();
            rt.frame(1. / 60.);
            assert!(rt.find("ERROR").is_some());
            let elements = rt.elements();
            let model = elements
                .iter()
                .find(|e| e.text.as_deref() == Some("gpt-6.3-astra"))
                .unwrap();
            let status = elements
                .iter()
                .find(|e| e.key.as_deref() == Some("agent-failure"))
                .unwrap();
            assert_eq!(status.text.as_deref(), Some(label));
            assert!(model.rect[0] + model.rect[2] <= status.rect[0]);
            assert!(status.rect[0] + status.rect[2] < rt.find("×").unwrap().0);
        }
    }
}

#[cfg(feature = "rune-ui")]
#[test]
fn panel_motion_slows_on_entry_and_accelerates_on_close() {
    let mut rt = rune::Runtime::new(
        OverlayState::new(Scene::Touch),
        ui::view,
        ui::OVERLAY_SIZE,
        rune::Env::new(true, 1.),
    );
    rt.poll = Some(ui::poll);
    let advance = |rt: &mut rune::Runtime<OverlayState>, frames| {
        for _ in 0..frames {
            rt.frame(0.01);
        }
        rt.find("capsule").unwrap().1
    };
    rt.frame(0.);
    let early = advance(&mut rt, 8);
    let middle = advance(&mut rt, 8);
    let rest = advance(&mut rt, 30);
    assert!(early < middle && middle <= rest && middle - early > rest - middle);
    let (x, y) = rt.find("×").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let start = advance(&mut rt, 2);
    assert!(!ui::finished(&rt.state));
    assert!(rt.hit_regions().is_empty());
    let midway = advance(&mut rt, 8);
    let late = advance(&mut rt, 8);
    assert!(start > midway && midway > late && midway - late > start - midway);
    for _ in 0..15 {
        rt.frame(0.01);
    }
    assert!(rt.find("capsule").is_none());
    assert!(ui::finished(&rt.state));
}

#[cfg(feature = "rune-ui")]
#[test]
fn agent_exit_clears_the_surface_on_the_first_finished_frame() {
    use rune::render::cpu_boot;
    let mut state = OverlayState::new(Scene::Agent);
    state.sources = Some(("Codex".into(), "OpenAI".into()));
    state.heading = Some("GPT-5.5".into());
    state.details = "Preview only".into();
    state.command = "printf hello".into();
    let size = ui::overlay_size(&state.theme);
    let (w, h) = (size.0 as u32, size.1 as u32);
    let mut rt = rune::Runtime::new(state, ui::view, size, rune::Env::new(true, 1.));
    rt.poll = Some(ui::poll);
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    rt.state.event(Event::Close);
    for _ in 0..20 {
        rt.frame(1. / 60.);
        if ui::finished(&rt.state) {
            break;
        }
    }
    assert!(ui::finished(&rt.state));
    let scene = cpu_boot::Scene::new(&rt.instances, &rt.text.atlas, &rt.images, (w, h), [0.; 4]);
    let mut buf = vec![0; (w * h * 4) as usize];
    cpu_boot::paint(&scene, &mut cpu_boot::Target::new(&mut buf, w, h), 1).unwrap();
    assert!(buf.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0));
}

#[cfg(feature = "rune-ui")]
#[test]
fn success_auto_exit_wakes_before_removal_and_moves_up() {
    let mut state = OverlayState::new(Scene::Success);
    state.collapsed = true;
    state.sources = Some(("Codex".into(), "OpenAI".into()));
    let mut rt = rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
    rt.poll = Some(ui::poll);
    for _ in 0..100 {
        rt.frame(0.01);
    }
    let resting = rt.find("capsule").unwrap().1;
    // An idle native window only polls again at the requested wake.
    assert!(rt.next_wake().unwrap().as_secs_f64() <= 0.281);
    for _ in 0..40 {
        rt.frame(0.01);
    }
    assert!(rt.find("capsule").unwrap().1 < resting);
    assert!(rt.next_wake().unwrap().is_zero());
    for _ in 0..11 {
        rt.frame(0.01);
    }
    assert!(ui::finished(&rt.state));
    assert!(rt.find("capsule").is_none());
}

#[cfg(feature = "rune-ui")]
#[test]
fn closing_during_success_exit_keeps_the_original_deadline() {
    let mut rt = rune::Runtime::new(
        OverlayState::new(Scene::Success),
        ui::view,
        ui::OVERLAY_SIZE,
        rune::Env::new(true, 1.),
    );
    rt.poll = Some(ui::poll);
    for _ in 0..140 {
        rt.frame(0.01);
    }
    let y = rt.find("capsule").unwrap().1;
    rt.state.event(Event::Close);
    rt.frame(0.01);
    assert!(rt.find("capsule").unwrap().1 < y);
    for _ in 0..10 {
        rt.frame(0.01);
    }
    assert!(ui::finished(&rt.state));
}

#[cfg(feature = "rune-ui")]
#[test]
fn ssh_waits_for_authentication_before_announcing_connection() {
    for (japanese, waiting, success) in [
        (true, "SSH · 接続中", "SSH · 接続完了"),
        (false, "SSH · Connecting", "SSH · Connected"),
    ] {
        let mut state = OverlayState::new(Scene::Secret);
        state.operation = Some(keyveil_overlay::CredentialOperation::Ssh);
        state.japanese = japanese;
        state.secret.insert("preview");
        state.submit_credential();
        assert_eq!(state.scene, Scene::Running);
        assert_eq!(state.heading.as_deref(), Some(waiting));
        assert!(state.secret.is_empty());
        assert!(state.take_answer().is_some());
        state.tick(1.);
        state.tick(4.);
        assert!(!state.closed);
        assert_eq!(state.scene, Scene::Running);
        state.finish_operation();
        assert_eq!(state.heading.as_deref(), Some(success));
        state.tick(4.1);
        state.tick(5.7);
        assert!(state.closed);
    }
}

#[test]
fn pam_waiting_end_is_not_a_touch_confirmation() {
    let mut s = OverlayState::new(Scene::Touch);
    s.event(Event::WaitingFinished);
    assert_eq!(s.touch, Touch::WaitingFinished);
    assert_eq!(s.label(), "完了");
    s.japanese = false;
    assert_eq!(s.label(), "Completed");
    s.tick(0.32);
    assert_eq!(s.touch_progress, 1.);
}
