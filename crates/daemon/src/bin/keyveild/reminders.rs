#[path = "reminders/output.rs"]
mod output;
pub use output::Output;
use std::{
    fs, io,
    path::Path,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Default)]
pub struct Policy {
    pub waiting_after: Option<Duration>,
    pub key_left_after: Option<Duration>,
}
#[derive(Clone, Copy, Default)]
pub struct Inputs {
    pub waiting: bool,
    pub locked: bool,
    pub key_connected: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub waiting_reminder: bool,
    pub key_left_reminder: bool,
}
pub struct ReminderTracker {
    policy: Policy,
    waiting_since: Option<Instant>,
    connected_since: Option<Instant>,
}
impl ReminderTracker {
    pub fn new(policy: Policy) -> Self {
        Self {
            policy,
            waiting_since: None,
            connected_since: None,
        }
    }
    pub fn update(&mut self, input: Inputs, now: Instant) -> State {
        if input.locked {
            self.waiting_since = None;
            self.connected_since = None;
            return State::default();
        }
        State {
            waiting_reminder: elapsed(
                &mut self.waiting_since,
                input.waiting,
                self.policy.waiting_after,
                now,
            ),
            key_left_reminder: elapsed(
                &mut self.connected_since,
                input.key_connected,
                self.policy.key_left_after,
                now,
            ),
        }
    }
}
fn elapsed(
    since: &mut Option<Instant>,
    active: bool,
    delay: Option<Duration>,
    now: Instant,
) -> bool {
    if !active || delay.is_none() {
        *since = None;
        return false;
    }
    let started = *since.get_or_insert(now);
    now.saturating_duration_since(started) >= delay.unwrap()
}

/// Count USB devices with Yubico's vendor ID. USB interface entries have no idVendor.
/// Errors remain visible so callers can clear notifications when observation is lost.
pub fn connected_yubikeys(sysfs_root: &Path) -> io::Result<usize> {
    let mut count = 0;
    for entry in fs::read_dir(sysfs_root)? {
        let entry = entry?;
        match fs::read_to_string(entry.path().join("idVendor")) {
            Ok(vendor) if vendor.trim().eq_ignore_ascii_case("1050") => count += 1,
            Ok(_) => (),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tracker() -> ReminderTracker {
        ReminderTracker::new(Policy {
            waiting_after: Some(Duration::from_secs(5)),
            key_left_after: Some(Duration::from_secs(10)),
        })
    }
    #[test]
    fn waiting_and_key_presence_have_independent_lifetimes() {
        let start = Instant::now();
        let mut tracker = tracker();
        let mut input = Inputs {
            waiting: true,
            key_connected: true,
            locked: false,
        };
        assert_eq!(tracker.update(input, start), State::default());
        assert_eq!(
            tracker.update(input, start + Duration::from_secs(5)),
            State {
                waiting_reminder: true,
                key_left_reminder: false
            }
        );
        input.waiting = false;
        assert_eq!(
            tracker.update(input, start + Duration::from_secs(10)),
            State {
                waiting_reminder: false,
                key_left_reminder: true
            }
        );
        input.key_connected = false;
        assert_eq!(
            tracker.update(input, start + Duration::from_secs(11)),
            State::default()
        );
    }
    #[test]
    fn locking_clears_both_timers_and_unlock_starts_again() {
        let start = Instant::now();
        let mut tracker = tracker();
        let mut input = Inputs {
            waiting: true,
            key_connected: true,
            locked: false,
        };
        tracker.update(input, start);
        assert_eq!(
            tracker.update(input, start + Duration::from_secs(10)),
            State {
                waiting_reminder: true,
                key_left_reminder: true
            }
        );
        input.locked = true;
        assert_eq!(
            tracker.update(input, start + Duration::from_secs(11)),
            State::default()
        );
        input.locked = false;
        assert_eq!(
            tracker.update(input, start + Duration::from_secs(12)),
            State::default()
        );
        assert_eq!(
            tracker.update(input, start + Duration::from_secs(17)),
            State {
                waiting_reminder: true,
                key_left_reminder: false
            }
        );
    }
    #[test]
    fn reminders_are_disabled_by_default() {
        let mut tracker = ReminderTracker::new(Policy::default());
        let input = Inputs {
            waiting: true,
            key_connected: true,
            locked: false,
        };
        let start = Instant::now();
        tracker.update(input, start);
        assert_eq!(
            tracker.update(input, start + Duration::from_secs(99999)),
            State::default()
        );
    }
    #[test]
    fn usb_scan_counts_devices_and_last_removal() {
        let root = std::env::temp_dir().join(format!("keyveil-usb-test-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        for (name, vendor) in [("1-1", "1050\n"), ("1-2", "1050\n"), ("1-3", "1234\n")] {
            fs::create_dir(root.join(name)).unwrap();
            fs::write(root.join(name).join("idVendor"), vendor).unwrap();
        }
        fs::create_dir(root.join("1-1:1.0")).unwrap();
        assert_eq!(connected_yubikeys(&root).unwrap(), 2);
        fs::remove_dir_all(root.join("1-1")).unwrap();
        assert_eq!(connected_yubikeys(&root).unwrap(), 1);
        fs::remove_dir_all(root.join("1-2")).unwrap();
        assert_eq!(connected_yubikeys(&root).unwrap(), 0);
        fs::remove_dir_all(&root).unwrap();
        assert!(connected_yubikeys(&root).is_err());
    }
}
