#[cfg(test)]
mod tests {
    use keyveil_agent::{Invocation, identify};
    use keyveil_core::{Config, Level};
    use keyveil_history::*;
    use std::{fs, os::unix::fs::MetadataExt};
    pub(super) fn sample() -> Invocation {
        Invocation::parse(
            &["--impact", "impact-marker", "--", "/bin/echo", "arg-marker"].map(String::from),
            "/cwd-marker".into(),
        )
        .unwrap()
    }
    #[test]
    fn privacy_matrix() {
        for level in [Level::Off, Level::Trace] {
            for flags in 0..16 {
                let root = tempfile::tempdir().unwrap();
                let dir = root.path().join("state");
                let mut config = Config::default();
                config.logging.level = level;
                let policy = &mut config.audit;
                policy.enabled = flags & 8 != 0;
                policy.include_arguments = flags & 1 != 0;
                policy.include_cwd = flags & 2 != 0;
                policy.include_impact = flags & 4 != 0;
                let store = History::new(dir.clone(), policy.clone());
                store
                    .record(Record::received(
                        "id",
                        1,
                        &sample(),
                        identify(&[], None, None, None),
                        false,
                    ))
                    .unwrap();
                if !policy.enabled {
                    assert!(!dir.exists());
                    continue;
                }
                let file = dir.join("audit.jsonl");
                assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
                assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
                let data = fs::read_to_string(file).unwrap();
                for (marker, allowed) in [
                    ("arg-marker", policy.include_arguments),
                    ("cwd-marker", policy.include_cwd),
                    ("impact-marker", policy.include_impact),
                ] {
                    assert_eq!(data.contains(marker), allowed);
                }
            }
        }
    }
}

#[cfg(test)]
mod retention {
    use super::tests::sample;
    use keyveil_agent::identify;
    use keyveil_core::Audit;
    use keyveil_history::{History, Record};
    use std::fs;

    #[test]
    fn simultaneous_updates_and_expiry() {
        let tmp = tempfile::tempdir().unwrap();
        let h = History::new(tmp.path().join("state"), Audit::default());
        std::thread::scope(|scope| {
            for i in 0..12 {
                let h = &h;
                scope.spawn(move || {
                    h.record(Record::received(
                        &i.to_string(),
                        1,
                        &sample(),
                        identify(&[], None, None, None),
                        false,
                    ))
                    .unwrap()
                });
            }
        });
        let path = tmp.path().join("state/audit.jsonl");
        let mut data = fs::read(&path).unwrap();
        data.extend(b"{bad}\n");
        fs::write(&path, data).unwrap();
        assert_eq!(h.read(30 * 86400).unwrap().len(), 12);
        assert!(h.read(30 * 86400 + 1).unwrap().is_empty());
        assert_eq!(fs::metadata(path).unwrap().len(), 0);
    }
    #[test]
    fn newest_within_budget() {
        let tmp = tempfile::tempdir().unwrap();
        let h = History::new(
            tmp.path().join("state"),
            Audit {
                include_impact: true,
                ..Audit::default()
            },
        );
        let mut inv = sample();
        inv.impact = "x".repeat(25_000_000);
        for t in 1..=2 {
            h.record(Record::received(
                "id",
                t,
                &inv,
                identify(&[], None, None, None),
                false,
            ))
            .unwrap();
        }
        let rows = h.read(3).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].timestamp, 2);
    }
    #[test]
    fn unsafe_storage() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("state");
        let h = History::new(dir.clone(), Audit::default());
        std::os::unix::fs::symlink(tmp.path(), &dir).unwrap();
        assert!(
            h.record(Record::received(
                "id",
                1,
                &sample(),
                identify(&[], None, None, None),
                false
            ))
            .is_err()
        );
        assert!(!tmp.path().join("audit.jsonl").exists());
    }
}
