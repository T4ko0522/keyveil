pub mod yubikey;

pub use yubikey::connected_count as connected_keys;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Connected,
    Disconnected,
}

#[derive(Default)]
pub struct Presence(Option<usize>);

impl Presence {
    pub fn observe(&mut self, count: Option<usize>) -> Option<Change> {
        let previous = std::mem::replace(&mut self.0, count)?;
        match count?.cmp(&previous) {
            std::cmp::Ordering::Greater => Some(Change::Connected),
            std::cmp::Ordering::Less => Some(Change::Disconnected),
            std::cmp::Ordering::Equal => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_between_successful_scans_are_announced() {
        let mut presence = Presence::default();
        assert_eq!(presence.observe(Some(1)), None);
        assert_eq!(presence.observe(Some(2)), Some(Change::Connected));
        assert_eq!(presence.observe(Some(1)), Some(Change::Disconnected));
        assert_eq!(presence.observe(Some(1)), None);
        assert_eq!(presence.observe(None), None);
        assert_eq!(presence.observe(Some(0)), None);
    }
}
