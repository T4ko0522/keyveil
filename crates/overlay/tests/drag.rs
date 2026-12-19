#![cfg(feature = "rune-ui")]
use keyveil_overlay::{OverlayState, Scene, ui};

fn runtime() -> rune::Runtime<OverlayState> {
    let mut state = OverlayState::new(Scene::Agent);
    state.theme.animation = false;
    state.details = "Select this text".into();
    state.command = "sudo /bin/true".into();
    let size = ui::overlay_size(&state.theme);
    let mut runtime = rune::Runtime::new(
        state,
        ui::view,
        size,
        rune::Env {
            system_dark: true,
            scale: 1.,
        },
    );
    runtime.frame(0.);
    runtime
}

#[test]
fn upward_header_drag_collapses_without_closing() {
    let mut rt = runtime();
    let (x, y) = rt.find("heading").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x, y - 18.);
    rt.pointer_up(x, y - 18.);
    rt.frame(0.);
    assert!(rt.state.collapsed);
    assert!(!rt.state.closed);
}

#[test]
fn small_downward_horizontal_and_body_drags_do_not_collapse() {
    for (key, dx, dy) in [
        ("heading", 0., -4.),
        ("heading", 0., 20.),
        ("heading", 40., -18.),
        ("command-block", 0., -18.),
    ] {
        let mut rt = runtime();
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x + dx, y + dy);
        rt.pointer_up(x + dx, y + dy);
        rt.frame(0.);
        assert!(!rt.state.collapsed, "{key}, {dx}, {dy}");
    }
}

#[test]
fn header_button_collapses_and_collapsed_drag_stays_collapsed() {
    let mut rt = runtime();
    let (x, y) = rt.find("collapse-toggle").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.);
    assert!(rt.state.collapsed);
    let (x, y) = rt.find("heading").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x, y - 18.);
    rt.pointer_up(x, y - 18.);
    rt.frame(0.);
    assert!(rt.state.collapsed);
}
