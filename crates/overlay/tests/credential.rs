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
fn ui_scale_preserves_panel_layout_and_input() {
    for scale in [0.5, 1., 1.25, 2.] {
        let mut state = OverlayState::new(Scene::Confirm);
        state.theme.animation = false;
        state.theme.scale = scale;
        let size = ui::overlay_size(&state.theme);
        assert_eq!(size, (644. * scale, 328. * scale));
        let mut rt = rune::Runtime::new(state, ui::view, size, rune::Env::new(true, 2.));
        rt.frame(0.);
        assert_eq!(rt.zoom(), scale);
        // Rune reports hit locations in layout points, independent of display and UI scale.
        assert_eq!(rt.find("×").unwrap().0, (604. + 460.) / 2. - 16.);
        let (x, y) = rt.find("OK").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.06);
        assert!(matches!(
            rt.state.take_answer(),
            Some(CredentialAnswer::Confirmed)
        ));
    }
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

#[test]
fn pin_notice_stays_between_long_description_and_input_without_blocking_submission() {
    for size in [11., 20.] {
        for notice in ["Remaining attempts: 2", "残された試行回数: 1"] {
            let mut rt = runtime(Scene::Secret);
            rt.state.theme.font_size = size;
            rt.state.details = "Long context ".repeat(100);
            rt.state.secret_label = "PIN".into();
            rt.state.pin_notice = Some(notice.into());
            rt.frame(0.);
            let (_, details_y) = rt.find("details").unwrap();
            let (_, notice_y) = rt.find("pin-notice").unwrap();
            let (_, input_y) = rt.find("secret").unwrap();
            assert!(details_y < notice_y && notice_y < input_y);
            assert!(input_y + 22. < ui::OVERLAY_SIZE.1, "{size}: {input_y}");
            rt.state.secret.insert("dummy");
            rt.state.submit_credential();
            assert!(rt.state.pin_notice.is_none());
            assert!(matches!(
                rt.state.take_answer(),
                Some(CredentialAnswer::Secret(_))
            ));
        }
    }
    let mut rt = runtime(Scene::Secret);
    rt.frame(0.);
    assert!(rt.find("pin-notice").is_none());
}

#[test]
fn masked_input_starts_on_the_left_and_centers_the_caret_vertically() {
    for (width, size, value) in [(420., 11., "1234"), (604., 20., "12345678")] {
        let mut rt = runtime(Scene::Secret);
        rt.state.theme.width = width;
        rt.state.theme.font_size = size;
        rt.state.secret = rune::SecretInput::new(value);
        rt.frame(0.);
        let (x, y) = rt.find("secret").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.02);
        let [left, top, _, height] = rt
            .instances()
            .iter()
            .map(|i| i.rect)
            .find(|&[_, top, w, h]| w > 0. && w <= 2. && h >= 8. && (top - y).abs() < 22.)
            .expect("focused field paints a caret");
        assert!(
            (top + height / 2. - y).abs() <= 1.,
            "caret {top} + {height}/2, center {y}"
        );
        assert!(left < x - width / 4., "caret {left}, center {x}");
        assert_eq!(
            rt.state.secret.selection_range(),
            (value.len(), value.len())
        );
    }
}

#[test]
fn eye_clicks_toggle_the_mask_and_keep_input_focus() {
    let mut rt = runtime(Scene::Secret);
    rt.state.secret = rune::SecretInput::new("dummy");
    rt.frame(0.);
    let (x, y) = rt.find("secret").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.02);
    for (key, revealed) in [
        ("reveal-secret", true),
        ("hide-secret", false),
        ("reveal-secret", true),
    ] {
        let (eye, center) = rt.find(key).unwrap();
        assert!(eye > x && (center - y).abs() <= 1.);
        rt.pointer_down(eye, center);
        rt.frame(0.02);
        assert_ne!(rt.state.secret.is_revealed(), revealed);
        rt.pointer_up(eye, center);
        rt.pointer_move(x, y);
        rt.frame(0.02);
        assert_eq!(rt.state.secret.is_revealed(), revealed);
    }
    rt.physical_input(rune::PhysicalInput::FocusLost);
    rt.frame(0.02);
    assert!(!rt.state.secret.is_revealed());
    rt.key(rune::KeyEvent::from(rune::Key::Enter));
    rt.frame(0.02);
    assert!(rt.state.closed);
}

#[test]
fn sending_an_answer_waits_for_delivery_before_showing_blue() {
    for scene in [Scene::Secret, Scene::Confirm] {
        let mut rt = runtime(scene);
        rt.state.await_delivery = true;
        rt.state.secret.insert("sample");
        rt.state.details = "Prompt".into();
        rt.poll = Some(ui::poll);
        rt.frame(0.);
        rt.state.submit_credential();
        assert!(rt.state.take_answer().is_some());
        assert!(rt.state.secret.is_empty() && rt.state.details.is_empty());
        assert_eq!(rt.state.scene, Scene::Running);
        rt.frame(0.1);
        assert!(rt.find("check").is_none());
        rt.state.acknowledge("Git");
        rt.frame(0.1);
        assert_eq!(rt.state.scene, Scene::Acknowledged);
        assert_eq!(rt.state.heading.as_deref(), Some("Git · 完了"));
        assert!(rt.find("check").is_some());
        assert!(rt.find("unlock").is_none());
        rt.frame(1.2);
        assert!(ui::finished(&rt.state));
    }
}

#[test]
fn a_late_card_completion_cannot_reopen_a_dismissed_panel() {
    let mut state = OverlayState::new(Scene::Touch);
    state.operation = Some(keyveil_overlay::CredentialOperation::Age);
    state.event(Event::Close);
    state.finish_operation();
    assert!(state.closed);
    assert_eq!(state.scene, Scene::Touch);
}

#[test]
fn age_acknowledges_only_the_completed_card_operation_on_the_pin_panel() {
    for (ja, processing, waiting) in [
        (true, "age · 処理中", "age · キーにタッチ"),
        (false, "age · Processing", "age · Touch your security key"),
    ] {
        let mut rt = runtime(Scene::Secret);
        rt.state.japanese = ja;
        rt.state.operation = Some(keyveil_overlay::CredentialOperation::Age);
        rt.state.secret.insert("dummy!");
        rt.poll = Some(ui::poll);
        rt.frame(0.);
        rt.state.submit_credential();
        assert!(matches!(
            rt.state.take_answer(),
            Some(CredentialAnswer::Secret(_))
        ));
        assert!(rt.state.secret.is_empty());
        assert!(!rt.state.closed);
        assert_eq!(rt.state.heading.as_deref(), Some(processing));
        rt.state.wait_for_touch();
        rt.invalidate();
        rt.frame(0.1);
        assert_eq!(rt.state.heading.as_deref(), Some(waiting));
        assert!(rt.find("fingerprint").is_some());
        assert!(rt.find("secret").is_none());
        assert!(!rt.state.closed);
        rt.state.finish_operation();
        rt.invalidate();
        rt.frame(0.02);
        assert!(!rt.state.closed);
        assert_ne!(rt.state.scene, Scene::Success);
        assert_eq!(
            rt.state.heading.as_deref(),
            Some(if ja {
                "age · 完了"
            } else {
                "age · Completed"
            })
        );
        assert!(rt.find("check").is_some());
        assert!(rt.find("unlock").is_none() && rt.find("SUCCESS").is_none());
        rt.frame(1.2);
        assert!(ui::finished(&rt.state));
    }
}

#[test]
fn connection_checks_and_signatures_unlock_on_the_same_input_panel() {
    use keyveil_overlay::CredentialOperation::*;
    for (operation, running, done, icon) in [
        (Gpg, "GnuPG · 署名中", "GnuPG · 署名完了", "unlock"),
        (Ssh, "SSH · 接続中", "SSH · 接続完了", "SUCCESS"),
        (SshSign, "SSH · 署名中", "SSH · 署名完了", "unlock"),
    ] {
        assert_operation_result(operation, running, done, icon);
    }
}

fn assert_operation_result(
    operation: keyveil_overlay::CredentialOperation,
    running: &str,
    done: &str,
    icon: &str,
) {
    let mut rt = runtime(Scene::Secret);
    rt.state.theme.animation = true;
    rt.state.operation = Some(operation);
    rt.state.secret = rune::SecretInput::new("dummy");
    rt.state.secret_label = "PIN".into();
    rt.state.details = "Unlock".into();
    rt.poll = Some(ui::poll);
    for _ in 0..40 {
        rt.frame(1. / 60.);
    }
    let (x, y) = rt.find("secret").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.05);
    rt.key(rune::KeyEvent::from(rune::Key::Enter));
    rt.frame(0.02);
    assert_eq!(rt.state.scene, Scene::Running);
    assert_eq!(rt.state.heading.as_deref(), Some(running));
    assert!(!rt.state.closed && rt.state.secret.is_empty());
    assert!(rt.state.details.is_empty() && rt.state.secret_label.is_empty());
    assert!(matches!(
        rt.state.take_answer(),
        Some(CredentialAnswer::Secret(_))
    ));
    for _ in 0..25 {
        rt.frame(1. / 60.);
    }
    assert!(rt.find("secret").is_none());
    assert!(rt.find("signing-time").is_some());
    rt.state.finish_operation();

    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    assert_eq!(rt.state.scene, Scene::Success);
    assert_eq!(rt.state.heading.as_deref(), Some(done));
    assert!(rt.find(icon).is_some(), "{operation:?} should show {icon}");
    for _ in 0..65 {
        rt.frame(1. / 60.);
    }
    assert!(ui::finished(&rt.state));
}

#[test]
fn key_use_actions_follow_the_prompt_and_cancel_without_confirmation() {
    for quarter in 2..=8 {
        for (ja, details) in [
            (
                false,
                "Allow use of this key?\nTest User <demo@example.org>",
            ),
            (
                true,
                "この鍵の使用を許可しますか？\nTest User <demo@example.org>",
            ),
        ] {
            let mut state = OverlayState::new(Scene::Confirm);
            state.theme.animation = false;
            state.theme.scale = quarter as f32 / 4.;
            state.japanese = ja;
            state.details = details.into();
            let size = ui::overlay_size(&state.theme);
            let mut rt = rune::Runtime::new(state, ui::view, size, rune::Env::new(true, 1.));
            rt.frame(0.);
            let (_, prompt_y) = rt.find("details").unwrap();
            let (ok_x, ok_y) = rt.find("OK").unwrap();
            assert!(
                (ok_y - prompt_y).abs() < 1.0,
                "{quarter}: prompt {prompt_y}, OK {ok_y}"
            );
            let (cancel_x, cancel_y) = rt.find("cancel").unwrap();
            for (icon, label) in [("cancel-icon", "cancel-text"), ("OK-icon", "OK-text")] {
                let (icon_x, icon_y) = rt.find(icon).unwrap();
                let (text_x, text_y) = rt.find(label).unwrap();
                assert!(icon_x < text_x && (icon_y - text_y).abs() < 1.);
            }
            assert!((55.0..80.0).contains(&(ok_x - cancel_x)) && (ok_y - cancel_y).abs() < 1.);
            assert!(rt.find("details").unwrap().0 < cancel_x);
            rt.pointer_down(cancel_x, cancel_y);
            rt.pointer_up(cancel_x, cancel_y);
            rt.frame(0.04);
            assert!(rt.state.closed && rt.state.take_answer().is_none());
        }
    }
}

#[test]
fn signing_touch_keeps_the_capsule_and_the_original_success_icon() {
    use keyveil_overlay::CredentialOperation::*;
    for (operation, heading, done) in [
        (Gpg, "OpenPGP · タッチ待ちの可能性", "GnuPG · 署名完了"),
        (SshSign, "SSH · キーにタッチ", "SSH · 署名完了"),
    ] {
        for input in [false, true] {
            let mut rt = runtime(if input { Scene::Secret } else { Scene::Running });
            rt.state.operation = Some(operation);
            rt.state.theme.animation = true;
            rt.poll = Some(ui::poll);
            for _ in 0..30 {
                rt.frame(1. / 60.);
            }
            if input {
                rt.state.submit_credential();
                drop(rt.state.take_answer());
            }
            rt.state.wait_for_touch();
            for _ in 0..45 {
                rt.frame(1. / 60.);
            }
            assert_eq!(rt.state.heading.as_deref(), Some(heading));
            assert!(rt.find("fingerprint").is_some());
            assert!(!rt.state.closed);
            rt.state.finish_operation();
            rt.frame(1. / 60.);
            assert!(rt.find("capsule").is_some());
            assert_eq!(rt.state.heading.as_deref(), Some(done));
            for _ in 0..54 {
                rt.frame(1. / 60.);
            }
            assert!(rt.find(if input { "unlock" } else { "SUCCESS" }).is_some());
            for _ in 0..40 {
                rt.frame(1. / 60.);
            }
            assert!(ui::finished(&rt.state));
        }
    }
}

#[test]
fn enter_advances_to_the_repeat_field_before_submitting() {
    let mut rt = runtime(Scene::Secret);
    rt.state.repeat_label = Some("Again".into());
    rt.state.await_delivery = true;
    rt.frame(0.);
    let (x, y) = rt.find("secret").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.04);
    // After a mismatch the keyboard must be able to start a fresh pair.
    for (value, key) in [
        ("a", rune::PhysicalKeyCode::KeyA),
        ("b", rune::PhysicalKeyCode::KeyB),
    ] {
        rt.key_with(
            rune::Key::Text(value.into()).into(),
            key,
            value.chars().next(),
        );
        rt.frame(0.04);
        rt.key_with(rune::Key::Enter.into(), rune::PhysicalKeyCode::Enter, None);
        rt.frame(0.04);
    }
    assert!(rt.state.secret.is_empty() && rt.state.repeat_secret.is_empty());
    assert!(rt.state.take_answer().is_none());
    for repeat in [false, true] {
        rt.key_with(
            rune::Key::Text("a".into()).into(),
            rune::PhysicalKeyCode::KeyA,
            Some('a'),
        );
        rt.frame(0.04);
        assert!(!rt.state.secret.is_empty());
        assert_eq!(!rt.state.repeat_secret.is_empty(), repeat);
        rt.key_with(rune::Key::Enter.into(), rune::PhysicalKeyCode::Enter, None);
        rt.frame(0.04);
        if !repeat {
            assert!(rt.state.take_answer().is_none());
        }
    }
    let Some(CredentialAnswer::Secret(answer)) = rt.state.take_answer() else {
        panic!("second Enter did not submit the matching pair")
    };
    answer.expose_secret(|s| assert_eq!(s, "a"));
    assert!(rt.state.repeat_secret.is_empty());
}

#[test]
fn repeat_requires_equal_values_and_wipes_both_fields() {
    let mut rt = runtime(Scene::Secret);
    rt.state.repeat_label = Some("Again".into());
    rt.state.repeat_error = "Mismatch".into();
    rt.frame(0.);
    assert!(rt.find("repeat-secret").is_some());
    rt.state.secret.insert("dummy");
    rt.state.repeat_secret.insert("wrong");
    rt.state.submit_credential();
    assert!(rt.state.secret.is_empty() && rt.state.repeat_secret.is_empty());
    assert!(rt.state.take_answer().is_none() && !rt.state.closed);
    assert!(rt.state.details.contains("Mismatch"));
    rt.state.secret.insert("dummy");
    rt.state.repeat_secret.insert("dummy");
    rt.state.submit_credential();
    assert!(rt.state.secret.is_empty() && rt.state.repeat_secret.is_empty());
    assert!(matches!(
        rt.state.take_answer(),
        Some(CredentialAnswer::Secret(_))
    ));
}

#[test]
fn sudo_password_keeps_the_review_and_accepts_one_answer_per_prompt() {
    for scene in [Scene::Agent, Scene::Countdown] {
        let mut s = OverlayState::new(scene);
        s.heading = Some("submitted model".into());
        s.command = "sudo /bin/id".into();
        s.details = "Check identity".into();
        s.directory = Some("/work".into());
        s.sources = Some(("Codex".into(), "OpenAI".into()));
        for _ in 0..2 {
            assert!(s.begin_sudo_password());
            assert_eq!(s.scene, Scene::Secret);
            assert!(!s.begin_sudo_password());
            assert!(!s.has_answer());
            assert!(s.secret.is_empty());
            assert!(!s.secret.is_revealed());
            s.secret.insert("fixture");
            s.secret.toggle_visibility();
            s.submit_credential();
            s.submit_credential();
            assert!(s.has_answer());
            let Some(CredentialAnswer::Secret(answer)) = s.take_answer() else {
                panic!("missing password");
            };
            assert!(answer.expose_secret(|v| v == "fixture"));
            assert!(!s.has_answer());
            assert!(s.take_answer().is_none());
            s.end_sudo_password();
            assert!(!s.closed);
            assert_eq!(s.scene, scene);
            assert_eq!(s.heading.as_deref(), Some("submitted model"));
            assert_eq!(s.sources.as_ref().unwrap().0.name, "Codex");
            assert_eq!(s.details, "Check identity");
            assert_eq!(s.directory.as_deref(), Some("/work"));
            assert_eq!(s.command, "sudo /bin/id");
        }
    }
}

#[test]
fn sudo_auth_mode_controls_the_hint_and_password_prompt() {
    use keyveil_core::SudoAuthMode::*;
    for (mode, hint) in [
        (None, None),
        (Some(Password), Some("パスワード")),
        (Some(Yubikey), None),
        (Some(Either), Some("パスワード または YubiKey")),
        (Some(Both), Some("パスワード ＋ YubiKey")),
    ] {
        let mut rt = runtime(Scene::Agent);
        rt.state.command = "sudo /bin/id".into();
        rt.state.japanese = true;
        rt.state.sudo_auth_mode = mode;
        rt.frame(0.);
        let mode_text = |elements: &[rune::ElementInfo]| {
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some("sudo-auth-mode"))
                .and_then(|e| e.text.clone())
        };
        assert_eq!(mode_text(&rt.elements()).as_deref(), hint);
        assert_eq!(rt.find("sudo-auth-icon").is_some(), hint.is_some());
        assert!(rt.find("secret").is_none());
        let allowed = mode != Some(Yubikey);
        rt.update(|s, _| assert_eq!(s.begin_sudo_password(), allowed));
        rt.frame(0.04);
        assert_eq!(rt.find("secret").is_some(), allowed);
        assert_eq!(mode_text(&rt.elements()).as_deref(), hint);
        let icon = rt.find("sudo-auth-icon");
        assert_eq!(icon.is_some(), matches!(mode, Some(Password | Both)));
        if let Some((x, y)) = icon {
            let (text_x, text_y) = rt.find("sudo-auth-mode").unwrap();
            assert!(x < text_x && (y - text_y).abs() < 1.);
        }
        let captions = rt
            .elements()
            .into_iter()
            .filter(|e| matches!(e.key.as_deref(), Some("sudo-auth-mode" | "secret-label")))
            .filter_map(|e| e.text)
            .collect::<Vec<_>>();
        if allowed {
            assert_eq!(captions, [hint.unwrap_or("sudo の認証情報")]);
        } else {
            assert!(captions.is_empty());
        }
        rt.update(|s, _| {
            s.end_sudo_password();
            s.scene = Scene::Success;
        });
        rt.frame(0.04);
        assert_eq!(mode_text(&rt.elements()), None);
        assert!(rt.find("sudo-auth-icon").is_none());
    }
}

#[test]
fn sudo_password_fits_below_the_review_and_accepts_enter_only_after_focus() {
    for plugin in [false, true] {
        let mut rt = runtime(Scene::Agent);
        let s = &mut rt.state;
        s.theme.font_size = 20.;
        s.theme.width = 380.;
        s.sudo_auth_mode = Some(keyveil_core::SudoAuthMode::Either);
        s.command = format!("sudo /bin/example {}", "argument ".repeat(80));
        s.directory = Some("/work".into());
        s.details = "Changes ".repeat(120);
        s.plan = Some(keyveil_overlay::ReviewPlan::new("Diff"));
        if plugin {
            s.heading = Some("nh".into());
            s.provider_command = Some("nh os switch".into());
        } else {
            s.sources = Some(("Codex".into(), "OpenAI".into()));
            s.heading = Some("model".into());
        }
        assert!(s.begin_sudo_password());
        rt.frame(0.);
        assert!(rt.find("agent-status").is_none());
        assert!(rt.find("plan-toggle").is_some());
        rt.click("command-toggle");
        rt.frame(0.04);
        let elements = rt.elements();
        let rect = |key| {
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .rect
        };
        let [_, top, _, h] = rect("command-block");
        let [_, caption, _, label] = rect("sudo-auth-mode");
        let [_, y, _, field] = rect("secret-field");
        let [_, _, _, panel] = rect("body");
        assert!(top + h <= caption && caption + label <= y);
        assert!(
            y + field < panel && panel <= ui::OVERLAY_SIZE.1,
            "{y} + {field}, panel {panel}"
        );
        rt.key(rune::KeyEvent::from(rune::Key::Enter));
        rt.frame(0.04);
        assert!(rt.state.take_answer().is_none());
        rt.click("secret");
        rt.state.secret.insert("sample");
        rt.key(rune::KeyEvent::from(rune::Key::Enter));
        rt.frame(0.04);
        assert!(matches!(
            rt.state.take_answer(),
            Some(CredentialAnswer::Secret(_))
        ));
        assert!(!rt.state.closed);
    }
}

#[test]
fn sudo_password_rejects_late_prompts_and_discards_withdrawn_answers() {
    for submit in [false, true] {
        let mut s = OverlayState::new(Scene::Agent);
        s.command = "sudo /bin/id".into();
        assert!(s.begin_sudo_password());
        s.secret.insert("discard");
        s.secret.toggle_visibility();
        if submit {
            s.submit_credential();
        }
        s.end_sudo_password();
        assert!(s.secret.is_empty() && !s.secret.is_revealed());
        assert!(s.take_answer().is_none());
        assert!(s.begin_sudo_password());
        s.secret.insert("cancelled");
        s.cancel_credential();
        s.end_sudo_password();
        assert!(s.closed && s.secret.is_empty());
        assert!(s.take_answer().is_none());
        assert!(!s.begin_sudo_password());
    }
    for scene in [Scene::Running, Scene::Success, Scene::Error] {
        let mut s = OverlayState::new(scene);
        s.command = "sudo /bin/id".into();
        assert!(!s.begin_sudo_password());
    }
}

#[test]
fn sudo_password_distinguishes_user_cancellation_from_lost_display_even_after_enter() {
    for submitted in [false, true] {
        for cancelled in [false, true] {
            let mut s = OverlayState::new(Scene::Agent);
            s.command = "sudo /bin/id".into();
            assert!(s.begin_sudo_password());
            s.secret.insert("fixture");
            if submitted {
                s.submit_credential();
            }
            if cancelled {
                s.cancel_credential();
                assert!(matches!(s.take_answer(), Some(CredentialAnswer::Cancelled)));
            } else {
                s.event(keyveil_overlay::Event::Close);
                assert!(s.take_answer().is_none());
            }
            assert!(s.closed && s.secret.is_empty());
        }
    }
}

#[test]
fn sudo_password_does_not_change_the_plugin_result_into_an_unlock() {
    let mut rt = runtime(Scene::Agent);
    rt.state.command = "sudo /bin/example".into();
    rt.state.heading = Some("nh".into());
    assert!(rt.state.begin_sudo_password());
    rt.state.tick(1.);
    rt.state.end_sudo_password();
    rt.state.scene = Scene::Success;
    rt.frame(0.);
    assert!(rt.find("SUCCESS").is_some());
    assert!(rt.find("unlock").is_none());
}
