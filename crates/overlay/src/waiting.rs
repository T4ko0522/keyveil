/// Public waiting information. Authentication deadlines are independent of launch timers.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Waiting {
    pub queued: usize,
    pub elapsed_seconds: f64,
    pub deadline_seconds: Option<f64>,
}
impl Waiting {
    pub fn remaining_fraction(self) -> Option<f32> {
        self.deadline_seconds
            .filter(|seconds| seconds.is_finite() && *seconds > 0.)
            .map(|seconds| (1. - self.elapsed_seconds.max(0.) / seconds).clamp(0., 1.) as f32)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{OverlayState, Scene};
    #[test]
    fn unknown_deadline_has_no_ring_and_known_deadline_counts_down() {
        let mut waiting = Waiting::default();
        assert_eq!(waiting.remaining_fraction(), None);
        waiting.deadline_seconds = Some(60.);
        waiting.elapsed_seconds = 15.;
        assert_eq!(waiting.remaining_fraction(), Some(0.75));
        waiting.elapsed_seconds = 70.;
        assert_eq!(waiting.remaining_fraction(), Some(0.));
    }
    #[test]
    fn waiting_clock_does_not_change_launch_countdown() {
        let mut state = OverlayState::new(Scene::Countdown);
        state.waiting = Some(Waiting {
            elapsed_seconds: 90.,
            queued: 2,
            deadline_seconds: Some(120.),
        });
        state.tick(1.);
        assert_eq!(state.countdown, 2);
        assert_eq!(state.waiting.unwrap().remaining_fraction(), Some(0.25));
    }
}
