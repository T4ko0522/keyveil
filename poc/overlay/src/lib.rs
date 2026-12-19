#[cfg(test)]
mod tests {
    use keyveil_overlay::*;
    #[test]
    fn presentation_has_one_owner_and_requires_timestamp() {
        let mut gate = PresentationGate::new(10, 3);
        assert!(!gate.confirm(11, 3, Some(1)));
        assert!(!gate.confirm(10, 2, Some(1)));
        assert!(!gate.confirm(10, 3, None));
        assert!(gate.confirm(10, 3, Some(1)));
        assert!(!gate.confirm(10, 3, Some(1)));
    }
    #[test]
    fn collapse_is_manual_and_wait_end_is_unknown() {
        let mut state = OverlayState::new(Scene::Touch);
        state.event(Event::WaitEnded);
        assert!(!state.collapsed);
        assert_eq!(state.touch, Touch::Unknown);
        state.event(Event::ToggleCollapse);
        assert!(state.collapsed);
    }
}
