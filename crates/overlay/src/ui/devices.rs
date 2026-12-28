use super::{OverlayState, Panel, Scene};
use keyveil_core::usb::{Change, Presence, connected_keys};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

pub(super) fn monitor(panel: Panel, stop: mpsc::Receiver<()>) {
    std::thread::spawn(move || {
        let mut presence = Presence::default();
        let mut clear_at = None;
        loop {
            let count = connected_keys().ok();
            let change = presence.observe(count);
            if change.is_some() || clear_at.is_some_and(|end| Instant::now() >= end) {
                clear_at = change.map(|_| Instant::now() + Duration::from_millis(1500));
                panel.update_if(move |s, _| {
                    let visible = !s.closed && !s.hidden && !s.output_lost;
                    let next = change.filter(|_| visible);
                    std::mem::replace(&mut s.key_change, next) != next
                });
            }
            if stop.recv_timeout(Duration::from_millis(250)) != Err(mpsc::RecvTimeoutError::Timeout)
            {
                break;
            }
        }
    });
}

pub(super) fn message(state: &OverlayState) -> Option<&'static str> {
    if state.closed
        || state.sudo_auth_mode == Some(keyveil_core::SudoAuthMode::Password)
        || state.hidden
        || state.touch.shows_check()
        || !matches!(
            state.scene,
            Scene::Touch | Scene::Agent | Scene::Countdown | Scene::Secret | Scene::Confirm
        )
    {
        return None;
    }
    Some(match (state.key_change?, state.japanese) {
        (Change::Connected, true) => "キーを接続しました",
        (Change::Disconnected, true) => "キーを取り外しました",
        (Change::Connected, false) => "Key connected",
        (Change::Disconnected, false) => "Key disconnected",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sudo_auth_mode_hides_device_notices_only_for_password() {
        use keyveil_core::SudoAuthMode::*;
        let mut state = OverlayState::new(Scene::Agent);
        state.key_change = Some(Change::Connected);
        for mode in [Password, Yubikey, Either, Both] {
            state.sudo_auth_mode = Some(mode);
            assert_eq!(message(&state).is_some(), mode != Password);
        }
    }

    #[test]
    fn hiding_the_request_discards_its_device_notice() {
        let mut state = OverlayState::new(Scene::Touch);
        state.key_change = Some(Change::Connected);
        assert!(message(&state).is_some());
        state.event(crate::Event::Hidden(true));
        state.event(crate::Event::Hidden(false));
        assert_eq!(message(&state), None);
    }

    #[test]
    fn notices_are_local_to_a_visible_wait_and_yield_to_confirmation() {
        let mut state = OverlayState::new(Scene::Touch);
        state.japanese = true;
        assert_eq!(message(&state), None);
        state.key_change = Some(Change::Connected);
        assert_eq!(message(&state), Some("キーを接続しました"));
        state.hidden = true;
        assert_eq!(message(&state), None);
        state.hidden = false;
        state.japanese = false;
        state.key_change = Some(Change::Disconnected);
        assert_eq!(message(&state), Some("Key disconnected"));
        state.event(crate::Event::TouchConfirmed);
        assert_eq!(message(&state), None);
        let mut result = OverlayState::new(Scene::Error);
        result.key_change = Some(Change::Connected);
        assert_eq!(message(&result), None);
    }
}
