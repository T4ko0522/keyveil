use keyveil_overlay::{Event, OverlayState, Scene};
#[test]
fn each_review_invalidates_the_old_permit_even_if_resumed_between_samples() {
    for review in [
        Event::ToggleCommand,
        Event::Selection(true),
        Event::Hidden(true),
        Event::ToggleCollapse,
    ] {
        let mut state = OverlayState::new(Scene::Countdown);
        let original = state.launch_permit();
        let generation = state.presentation_generation();
        state.event(review);
        assert!(state.held());
        assert!(!original.commit());
        assert!(!state.launch_permit().commit());
        state.event(match review {
            Event::Selection(_) => Event::Selection(false),
            Event::Hidden(_) => Event::Hidden(false),
            _ => review,
        });
        assert!(!state.held());
        assert_ne!(generation, state.presentation_generation());
        assert!(state.launch_permit().commit());
    }
}

#[cfg(feature = "rune-ui")]
#[test]
fn selecting_text_blocks_launch_until_the_selection_clears() {
    use keyveil_overlay::ui;
    let mut state = OverlayState::new(Scene::Agent);
    state.theme.animation = false;
    state.command = "sudo /bin/true".into();
    state.details = "Choose this text".into();
    let mut rt = rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
    rt.frame(0.);
    let permit = rt.state.launch_permit();
    let (x, y) = rt.find("details-text").unwrap();
    rt.pointer_down(x - 16., y);
    rt.pointer_move(x + 16., y);
    rt.pointer_up(x + 16., y);
    rt.frame(0.02);
    assert!(rt.state.held());
    assert!(!permit.commit());
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.04);
    assert!(!rt.state.held());
}

#[cfg(feature = "rune-ui")]
#[test]
fn opening_a_plan_holds_launch_and_keeps_the_actual_command() {
    use keyveil_overlay::ui;
    let mut state = OverlayState::new(Scene::Agent);
    state.command = "sudo /bin/chmod 600 file".into();
    state.details = "change mode".into();
    state.plan = Some(("1 change".into(), "Native: 0644 → 0600".into()));
    state.theme.animation = false;
    let mut rt = rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
    rt.frame(0.);
    let permit = rt.state.launch_permit();
    for opened in [true, false] {
        let (x, y) = rt.find("plan-toggle").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.02);
        assert_eq!(rt.state.held(), opened);
        assert_eq!(rt.find("plan-text").is_some(), opened);
        assert!(rt.find("command-text").is_some());
        assert_eq!(rt.state.command, "sudo /bin/chmod 600 file");
    }
    assert!(!permit.commit());
}

#[cfg(feature = "rune-ui")]
#[test]
fn layout_changes_hold_launch_until_rune_clears_the_selection() {
    use keyveil_overlay::ui;
    for (key, toggle) in [
        ("command-text", Event::TogglePlan),
        ("plan-text", Event::TogglePlan),
        ("command-text", Event::ToggleCollapse),
    ] {
        let mut state = OverlayState::new(Scene::Agent);
        state.theme.animation = false;
        state.details = "change mode".into();
        state.command = "sudo /bin/chmod 600 file".into();
        state.plan = Some(("1 change".into(), "Native: 0644 → 0600".into()));
        let original = state.launch_permit();
        if matches!(toggle, Event::TogglePlan) {
            state.event(toggle);
        }
        let mut rt =
            rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
        rt.frame(0.);
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_down(x - 16., y);
        rt.pointer_move(x + 16., y);
        rt.pointer_up(x + 16., y);
        rt.frame(0.02);
        assert!(rt.selected_text().is_some(), "{key} {toggle:?}");
        rt.state.event(toggle);
        rt.frame(0.04);
        if rt.state.collapsed {
            rt.state.event(toggle);
            rt.frame(0.06);
        }
        assert!(rt.selected_text().is_some(), "{key} {toggle:?}");
        assert!(rt.state.held(), "{key} {toggle:?}");
        assert!(!rt.state.launch_permit().commit());
        let (x, y) = rt.find("command-text").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.08);
        assert!(rt.selected_text().is_none());
        assert!(!rt.state.held());
        assert!(!original.commit());
        assert!(rt.state.launch_permit().commit());
    }
}
