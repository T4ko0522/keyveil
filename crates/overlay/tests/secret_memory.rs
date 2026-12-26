#![cfg(feature = "rune-ui")]
use keyveil_overlay::{Event, OverlayState, Scene};
#[path = "../../credentials/tests/support/secret_allocation.rs"]
mod allocation;
use allocation::{fixture, observed, pending, track};

#[test]
fn secret_allocations_are_wiped_before_return_to_the_allocator() {
    // Negative control proves the observer can distinguish ordinary String destruction.
    drop(fixture());
    observed(false);

    let secret = rune::SecretInput::new(fixture());
    drop(secret);
    observed(true);

    for event in [Event::Close, Event::Escape, Event::ToggleCollapse] {
        let mut state = OverlayState::new(Scene::Secret);
        state.focused = true;
        state.secret = rune::SecretInput::new(fixture());
        state.event(event);
        assert!(state.secret.is_empty());
        drop(state);
        observed(true);
    }

    let mut state = OverlayState::new(Scene::Secret);
    state.secret = rune::SecretInput::new(fixture());
    state.submit_credential();
    assert!(state.secret.is_empty());
    assert!(pending(), "submission transfers ownership");
    let answer = state.take_answer().expect("submitted answer");
    drop(state);
    assert!(pending(), "answer owns the allocation");
    drop(answer);
    observed(true);

    let mut input = rune::SecretInput::new(fixture());
    input.replace("replacement-only");
    observed(true);
    observe_repeat();
    observe_render_copy();
    observe_frame_copies();
}

fn observe_frame_copies() {
    // Track the initialized TextEdit buffer made by the real panel view,
    // without retaining any reference into the committed tree.
    const WATCH: &str = "render-frame-dummy";
    fn inspect(element: &rune::El) -> usize {
        let mut tracked = 0;
        if let Some(input) = element.cold.get().and_then(|cold| cold.input.as_ref())
            && input.edit.text == WATCH
        {
            assert!(input.edit.is_secure());
            track(input.edit.text.as_bytes());
            tracked += 1;
        }
        tracked + element.children.iter().map(inspect).sum::<usize>()
    }
    fn view(state: &OverlayState, cx: &mut rune::Cx<OverlayState>) -> rune::El {
        let element = keyveil_overlay::ui::view(state, cx);
        if !state.secret.is_empty() {
            assert_eq!(inspect(&element), 1);
        }
        element
    }
    for (repeat, event) in [false, true].into_iter().flat_map(|repeat| {
        [
            Event::Close,
            Event::Escape,
            Event::ToggleCollapse,
            Event::Hidden(true),
        ]
        .map(|event| (repeat, event))
    }) {
        let mut state = OverlayState::new(Scene::Secret);
        state.theme.animation = false;
        state.focused = true;
        state.repeat_label = Some("Again".into());
        state.secret.insert(if repeat { "other" } else { WATCH });
        state
            .repeat_secret
            .insert(if repeat { WATCH } else { "other" });
        let mut rt = rune::Runtime::new(
            state,
            view,
            keyveil_overlay::ui::OVERLAY_SIZE,
            rune::Env::new(true, 1.),
        );
        rt.frame(0.);
        assert!(rt.find("repeat-secret").is_some());
        assert!(pending(), "the current frame retains its input snapshot");
        assert!(!rt.state.secret.is_empty() && !rt.state.repeat_secret.is_empty());
        rt.update(move |s, _| s.event(event));
        rt.frame(0.04);
        assert!(rt.state.secret.is_empty() && rt.state.repeat_secret.is_empty());
        observed(true);
    }
}

fn observe_repeat() {
    // Track each initialized allocation separately. Check at the event boundary,
    // before dropping the panel might hide a failure to clear a live field.
    for watch_repeat in [false, true] {
        for event in [
            Event::Close,
            Event::Escape,
            Event::ToggleCollapse,
            Event::Hidden(true),
        ] {
            let mut state = repeat_pair(watch_repeat, false);
            state.focused = true;
            state.event(event);
            observed(true);
            assert!(state.secret.is_empty() && state.repeat_secret.is_empty());
            assert!(state.take_answer().is_none());
        }
        for same in [false, true] {
            let mut state = repeat_pair(watch_repeat, same);
            state.submit_credential();
            assert!(state.secret.is_empty() && state.repeat_secret.is_empty());
            let answer = state.take_answer();
            assert_eq!(answer.is_some(), same);
            if same && !watch_repeat {
                assert!(pending());
            } else {
                observed(true);
            }
            drop(answer);
            observed(true);
        }
    }
}

fn repeat_pair(watch_repeat: bool, same: bool) -> OverlayState {
    let mut state = OverlayState::new(Scene::Secret);
    state.repeat_label = Some("Repeat".into());
    let tracked = rune::SecretInput::new(fixture());
    let other = rune::SecretInput::new(if same { "Q".repeat(64) } else { "R".repeat(64) });
    (state.secret, state.repeat_secret) = if watch_repeat {
        (other, tracked)
    } else {
        (tracked, other)
    };
    state
}

fn observe_render_copy() {
    let input = rune::SecretInput::new("render-only-dummy".repeat(8));
    let element = rune::secret_input(&input, rune::TextStyle::new(14., 400.));
    let edit = &element.cold.get().unwrap().input.as_ref().unwrap().edit;
    input.expose_secret(|original| {
        assert_eq!(edit.text, original);
        assert_ne!(edit.text.as_ptr(), original.as_ptr());
    });
    assert!(edit.is_secure());
    track(edit.text.as_bytes());
    drop(element);
    observed(true);
    assert!(!input.is_empty());
}
