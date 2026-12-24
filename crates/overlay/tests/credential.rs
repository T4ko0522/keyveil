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
fn signing_keeps_the_panel_mapped_from_submission_through_success() {
    use keyveil_overlay::CredentialOperation::*;
    for (operation, running, done) in [
        (Gpg, "GnuPG · 署名中", "GnuPG · 署名完了"),
        (Ssh, "SSH · 接続中", "SSH · 接続完了"),
        (SshSign, "SSH · 署名中", "SSH · 署名完了"),
    ] {
        assert_operation_unlocks(operation, running, done);
    }
}

fn assert_operation_unlocks(
    operation: keyveil_overlay::CredentialOperation,
    running: &str,
    done: &str,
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
    assert!(rt.find("unlock").is_some());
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
            rt.state.wait_for_signing_touch();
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
