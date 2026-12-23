use std::{fs, io, path::Path};

pub fn connected_count() -> io::Result<usize> {
    count_at(Path::new("/sys/bus/usb/devices"))
}

/// Count USB devices with Yubico's vendor ID. USB interface entries have no idVendor.
/// Errors remain visible so callers can clear notifications when observation is lost.
fn count_at(sysfs_root: &Path) -> io::Result<usize> {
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
    #[test]
    fn usb_scan_counts_devices_and_last_removal() {
        let root = std::env::temp_dir().join(format!("keyveil-usb-test-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        for (name, vendor) in [("1-1", "1050\n"), ("1-2", "1050\n"), ("1-3", "1234\n")] {
            fs::create_dir(root.join(name)).unwrap();
            fs::write(root.join(name).join("idVendor"), vendor).unwrap();
        }
        fs::create_dir(root.join("1-1:1.0")).unwrap();
        assert_eq!(count_at(&root).unwrap(), 2);
        fs::remove_dir_all(root.join("1-1")).unwrap();
        assert_eq!(count_at(&root).unwrap(), 1);
        fs::remove_dir_all(root.join("1-2")).unwrap();
        assert_eq!(count_at(&root).unwrap(), 0);
        fs::remove_dir_all(&root).unwrap();
        assert!(count_at(&root).is_err());
    }
}
