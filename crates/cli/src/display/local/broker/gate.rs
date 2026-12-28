use keyveil_agent::LaunchGate;
use keyveil_overlay::LaunchPermit;
use std::io;

/// The display process owns the clock and the revocable handle from Rune.
pub(super) struct Gate {
    timer: LaunchGate,
    frame: Option<(u64, LaunchPermit)>,
    last_visible: u64,
}

impl Gate {
    pub fn new(cache: bool) -> Self {
        Self {
            timer: LaunchGate::new(cache),
            frame: None,
            last_visible: 0,
        }
    }

    pub fn present(&mut self, generation: u64, permit: LaunchPermit, now: u64) -> io::Result<()> {
        self.timer
            .presented(Some(now), now)
            .map_err(io::Error::other)?;
        self.frame = Some((generation, permit));
        self.last_visible = now;
        Ok(())
    }

    pub fn observe(&mut self, generation: u64, visible: bool, now: u64) -> Option<u8> {
        let (armed, _) = self.frame.as_ref()?;
        if *armed != generation || !visible {
            // Detection can be delayed. Credit only time known to precede the hold.
            self.timer.hold(self.last_visible);
            self.frame = None;
            return None;
        }
        self.last_visible = now;
        Some(self.timer.remaining_ms(now).div_ceil(1000) as u8)
    }

    pub fn commit(&mut self, generation: u64, now: u64) -> bool {
        if !self.timer.ready(now) || !matches!(self.frame, Some((g, _)) if g == generation) {
            return false;
        }
        if self.frame.take().is_some_and(|(_, permit)| permit.commit()) {
            self.timer.mark_started(now).is_ok()
        } else {
            self.timer.hold(self.last_visible);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyveil_overlay::{Event, OverlayState, Scene};

    #[test]
    fn a_delayed_observation_cannot_count_time_while_the_ui_was_hidden() {
        let mut ui = OverlayState::new(Scene::Countdown);
        let mut gate = Gate::new(true);
        gate.present(0, ui.launch_permit(), 0).unwrap();
        assert_eq!(gate.observe(0, true, 1000), Some(2));
        ui.event(Event::Selection(true));
        assert_eq!(gate.observe(1, false, 5000), None);
        ui.event(Event::Selection(false));
        gate.present(2, ui.launch_permit(), 5500).unwrap();
        assert!(!gate.commit(2, 7499));
        assert!(gate.commit(2, 7500));
    }

    #[test]
    fn time_spent_on_hold_does_not_use_the_remaining_countdown() {
        let mut ui = OverlayState::new(Scene::Countdown);
        let mut gate = Gate::new(true);
        gate.present(0, ui.launch_permit(), 0).unwrap();
        assert_eq!(gate.observe(0, true, 1000), Some(2));
        ui.event(Event::ToggleCommand);
        assert_eq!(gate.observe(1, false, 1000), None);
        ui.event(Event::ToggleCommand);
        gate.present(2, ui.launch_permit(), 5000).unwrap();
        assert!(!gate.commit(2, 6999));
        assert!(gate.commit(2, 7000));
    }

    #[test]
    fn only_a_fresh_timed_frame_can_authorize_one_delivery() {
        let mut ui = OverlayState::new(Scene::Countdown);
        let mut gate = Gate::new(true);
        assert!(!gate.commit(0, 5000));
        gate.present(0, ui.launch_permit(), 5000).unwrap();
        assert!(!gate.commit(0, 7999));
        ui.event(Event::Selection(true));
        assert!(!gate.commit(0, 8000));
        ui.event(Event::Selection(false));
        let next = ui.presentation_generation();
        assert!(!gate.commit(next, 9000));
        gate.present(next, ui.launch_permit(), 9000).unwrap();
        assert!(!gate.commit(0, 12000));
        assert!(gate.commit(next, 12000));
        assert!(!gate.commit(next, 12001));
        assert!(gate.present(next + 1, ui.launch_permit(), 12002).is_err());
    }
}
