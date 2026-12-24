use keyveil_overlay::{Event, OverlayState, Scene};
#[cfg(feature = "rune-ui")]
use keyveil_overlay::{GitContext, PlanTone, ReviewPlan};

#[cfg(feature = "rune-ui")]
fn plan() -> ReviewPlan {
    let mut plan = ReviewPlan::new("1 change");
    plan.push(PlanTone::Source, "Native");
    plan.push(PlanTone::Plain, " · 0644 → 0600");
    plan
}

#[cfg(feature = "rune-ui")]
#[test]
fn the_directory_and_git_branch_stay_visible_with_the_plan() {
    use keyveil_overlay::ui;
    let mut state = OverlayState::new(Scene::Agent);
    state.theme.animation = false;
    state.command = "sudo /bin/chmod 600 file".into();
    state.details = "change mode".into();
    state.directory = Some("/home/test/project/sub".into());
    state.git = Some(GitContext {
        repository: "project".into(),
        branch: "topic/test".into(),
    });
    state.plan = Some(plan());
    let mut rt = rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
    for open in [false, true] {
        rt.frame(0.02);
        let elements = rt.elements();
        let item = |key| {
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"))
        };
        assert_eq!(item("details-text").text.as_deref(), Some("change mode"));
        let directory = item("directory");
        assert_eq!(directory.text.as_deref(), Some("/home/test/project/sub"));
        assert!(!directory.text_style.as_ref().unwrap().italic);
        let color = directory.text_color.unwrap();
        assert!(color.b > color.g && color.g > color.r);
        assert!(item("directory-icon").rect[0] < directory.rect[0]);
        assert_eq!(item("branch").text.as_deref(), Some("topic/test"));
        assert!(item("branch-icon").rect[0] < item("branch").rect[0]);
        assert_eq!(item("branch").rect[1], item("branch-icon").rect[1]);
        assert!(
            elements
                .iter()
                .any(|e| e.text.as_deref() == Some("project"))
        );
        assert_eq!(rt.find("plan-text").is_some(), open);
        assert!(rt.scroll_offset_f64("details").is_none());
        let (x, y) = rt.find("plan-toggle").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
}

#[cfg(feature = "rune-ui")]
#[test]
fn long_paths_and_branches_wrap_and_scroll_without_moving_the_command() {
    use keyveil_overlay::ui;
    let mut state = OverlayState::new(Scene::Agent);
    state.theme.animation = false;
    state.theme.width = 380.;
    state.theme.font_size = 20.;
    state.command = "sudo /bin/true".into();
    state.details = "Review".into();
    state.directory = Some(format!("/home/{}/src", "directory".repeat(14)));
    state.git = Some(GitContext {
        repository: "project".repeat(10),
        branch: format!("topic/{}", "branch".repeat(14)),
    });
    let size = ui::overlay_size(&state.theme);
    let mut rt = rune::Runtime::new(state, ui::view, size, rune::Env::new(true, 1.));
    rt.frame(0.);
    let command = rt.find("command-block").unwrap();
    let (x, y) = rt.find("details").unwrap();
    let (max_x, max_y) = rt.scroll_max_f64("details").unwrap();
    assert_eq!(max_x, 0.);
    assert!(max_y > 0.);
    rt.wheel(x, y, -2000.);
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    assert_eq!(rt.find("command-block").unwrap(), command);
    let elements = rt.elements();
    let rect = |key| {
        elements
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap()
            .rect
    };
    let [_, top, _, height] = rect("details");
    let [_, y, _, h] = rect("branch");
    assert!(
        (top + height - y - h).abs() < 1.,
        "branch ends at {}, viewport ends at {}",
        y + h,
        top + height
    );
    for key in ["directory", "repository", "branch"] {
        let [x, _, width, _] = rect(key);
        assert!(x + width <= size.0 - 40., "{key} overflows");
    }
}

#[cfg(feature = "rune-ui")]
#[test]
fn closing_the_plan_keeps_text_visible_until_the_command_moves_up() {
    use keyveil_overlay::ui;
    let mut state = OverlayState::new(Scene::Agent);
    state.command = "sudo /bin/chmod 600 file".into();
    state.details = "change mode".into();
    state.directory = Some("/tmp".into());
    let mut changes = plan();
    changes.push(PlanTone::Added, &"\n  file  0644 → 0600".repeat(12));
    state.plan = Some(changes);
    state.event(Event::TogglePlan);
    state.tick(1.);
    let mut rt = rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
    rt.frame(0.);
    let ([_, start, _, _], _) = rt.presented("plan-text").unwrap();
    let ([_, _, _, line], _) = rt.presented("details-text").unwrap();
    rt.click("plan-toggle");
    assert!(rt.find("plan-text").is_none());
    let mut shrinking = false;
    for _ in 0..36 {
        let ([_, y, _, h], _) = rt.presented("details").unwrap();
        if y + h >= start + line {
            shrinking = true;
            let (_, opacity) = rt.presented("plan-text").unwrap();
            assert!(
                opacity >= 0.5,
                "opacity {opacity} with {} px left",
                y + h - start
            );
        }
        rt.frame(1. / 60.);
    }
    assert!(shrinking);
    assert!(rt.presented("plan-text").is_none());
}

#[cfg(feature = "rune-ui")]
#[test]
fn a_short_plan_leaves_only_a_small_gap_before_the_command() {
    use keyveil_overlay::ui;
    let mut state = OverlayState::new(Scene::Agent);
    state.command = "sudo /bin/chmod 600 file".into();
    state.details = "change mode".into();
    state.plan = Some(plan());
    state.theme.animation = false;
    state.event(Event::TogglePlan);
    let mut rt = rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
    rt.frame(0.);
    let rect = |key| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap()
            .rect
    };
    let [_, y, _, height] = rect("plan-text");
    let gap = rect("command-block")[1] - y - height;
    assert!((4.0..=8.0).contains(&gap), "{gap}");
}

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
    state.plan = Some(plan());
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
        state.plan = Some(plan());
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
