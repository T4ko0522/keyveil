use std::{fs, io, path::Path};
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
