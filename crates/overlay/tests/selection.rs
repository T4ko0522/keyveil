#![cfg(feature = "rune-ui")]
use keyveil_overlay::{OverlayState, Scene, ui};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

fn overlay(command: &str) -> Runtime<OverlayState> {
    let mut state = OverlayState::new(Scene::Agent);
    state.theme.animation = false;
    state.details = "alpha beta".into();
    state.command = command.into();
    let mut rt = Runtime::new(state, ui::view, ui::OVERLAY_SIZE, Env::new(true, 1.));
    rt.frame(0.);
    rt
}

#[test]
fn a_folded_command_centers_the_text_and_controls() {
    let rt = overlay("first\nsecond");
    let center = rt.find("command-block").unwrap().1;
    for key in ["command-text", "command-copy", "command-toggle"] {
        let y = rt.find(key).unwrap().1;
        assert!((y - center).abs() <= 0.5, "{key} at {y}, center {center}");
    }
}

#[test]
fn copy_includes_the_hidden_command_tail() {
    let command = format!("sudo printf {}\n日本語", "abc ".repeat(80));
    let mut rt = overlay(&command);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    for key in ["command-copy", "command-toggle", "command-copy"] {
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.02);
        assert_eq!(
            clipboard.text().as_deref().map(String::as_str),
            Some(command.as_str())
        );
    }
}

#[test]
fn double_click_and_copy_words_in_details_and_code() {
    for (key, start, word) in [
        ("details-text", 40., "alpha"),
        ("command-text", 54., "sudo"),
    ] {
        let mut rt = overlay("sudo printf hello");
        let clipboard = rune::clipboard::memory();
        rt.use_clipboard(&clipboard);
        let y = rt.find(key).unwrap().1;
        assert!(
            !rt.hit_regions()
                .iter()
                .any(|&[l, t, r, b]| l <= 400. && 400. < r && t <= y && y < b),
            "empty space at {key}"
        );
        let x = start + 10.;
        assert!(
            rt.hit_regions()
                .iter()
                .any(|&[l, t, r, b]| l <= x && x < r && t <= y && y < b)
        );
        for _ in 0..2 {
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.05);
        }
        assert_eq!(rt.selected_text().as_deref(), Some(word));
        rt.key(KeyEvent {
            key: Key::Command('c'),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        rt.frame(0.02);
        assert_eq!(clipboard.text().as_deref().map(String::as_str), Some(word));
    }
}

#[test]
fn dragging_selects_text_without_collapsing() {
    let mut rt = overlay("sudo printf hello");
    let y = rt.find("details-text").unwrap().1;
    rt.pointer_down(40.5, y);
    rt.pointer_move(120., y);
    rt.pointer_up(120., y);
    rt.frame(0.02);
    assert_eq!(rt.selected_text().as_deref(), Some("alpha beta"));
    assert!(!rt.state.collapsed);
}

#[test]
fn command_uses_the_space_of_the_toggle_until_it_overflows() {
    let font = rune::TextStyle::new(11., 400.).lh(15.).mono();
    // Default panel minus outer padding, code padding, copy button and gap.
    let available = 604. - 40. - 28. - 26. - 8.;
    for unit in ["W", "日", "é"] {
        let mut command = String::from("sudo ");
        loop {
            let next = format!("{command}{unit}");
            if rune::text::measure(&next, &[], font, None).0 > available {
                assert!(overlay(&command).find("command-toggle").is_none(), "{unit}");
                assert!(overlay(&next).find("command-toggle").is_some(), "{unit}");
                break;
            }
            command = next;
        }
    }
    assert!(overlay("one\ntwo").find("command-toggle").is_some());
}
