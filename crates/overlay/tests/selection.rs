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
fn the_original_command_expands_to_sudo_and_copies_what_is_shown() {
    let original = "nh os switch --ask .#desktop";
    let actual = r#"sudo "-k" "-A" "--" "/bin/nh" "__privileged" "{}""#;
    let mut rt = overlay(actual);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update(|s, _| s.provider_command = Some(original.into()));
    rt.frame(0.02);
    for (open, expected) in [(false, original), (true, actual), (false, original)] {
        assert_eq!(rt.state.held(), open);
        let elements = rt.elements();
        let find = |key| elements.iter().find(|e| e.key.as_deref() == Some(key));
        let shown = find("command-text").unwrap();
        assert_eq!(shown.text.as_deref(), Some(expected));
        assert!(find("command-host").is_none());
        let center = rt.find("command-block").unwrap().1;
        for key in ["command-text", "command-copy", "command-toggle"] {
            let y = rt.find(key).unwrap().1;
            assert!((y - center).abs() <= 0.5, "{key} at {y}, center {center}");
        }
        if open {
            let block = find("command-block").unwrap();
            assert!(block.rect[3] <= 48., "a single line should stay compact");
        }
        for button in ["command-copy", "command-toggle"] {
            let (x, y) = rt.find(button).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.02);
        }
        assert_eq!(
            clipboard.text().as_deref().map(String::as_str),
            Some(expected)
        );
        assert_eq!(rt.state.command, actual);
    }
}

#[test]
fn a_long_flake_path_leaves_room_for_controls_and_copies_in_full() {
    let mut rt = overlay("sudo /bin/nh");
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    let original = format!(
        "nh os switch /home/{}/flake#desktop",
        "directory/".repeat(10)
    );
    rt.update(|s, _| {
        s.theme.width = 380.;
        s.theme.font_size = 20.;
        s.provider_command = Some(original.clone());
    });
    rt.frame(0.02);
    let elements = rt.elements();
    let find = |key| {
        elements
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap()
    };
    let command = find("command-text");
    assert!(command.text_cut && command.rect[2] > 0.);
    assert!(command.rect[0] + command.rect[2] < find("command-copy").rect[0]);
    assert!(find("command-toggle").rect[0] > find("command-copy").rect[0]);
    let (x, y) = rt.find("command-copy").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.02);
    assert_eq!(clipboard.text().as_deref(), Some(&original));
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
