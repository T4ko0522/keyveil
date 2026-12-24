use crate::diff;
use keyveil_agent::preview::PackageChange;
use keyveil_core::host::Program;
use std::{
    collections::HashMap,
    fs,
    io::Read,
    os::unix::fs::MetadataExt,
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};

const CURRENT: &str = "/run/current-system";
const LIMIT: u64 = 64 * 1024;
const SIZE_LIMIT: u64 = 16 * 1024 * 1024;

pub(crate) struct Comparison {
    pub changes: Vec<PackageChange>,
    /// NAR bytes in new-only paths and old-only paths, respectively.
    pub size: Option<(u64, u64)>,
}

fn valid_system(path: &Path) -> bool {
    let valid = |m: &fs::Metadata| m.uid() == 0 && m.mode() & 0o022 == 0;
    path.parent() == Some(Path::new("/nix/store"))
        && fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && valid(&m))
        && fs::metadata(path.join("nixos-version")).is_ok_and(|m| m.is_file() && valid(&m))
        && fs::metadata(path.join("bin/switch-to-configuration"))
            .is_ok_and(|m| m.is_file() && valid(&m) && m.mode() & 0o111 != 0)
}

fn query(args: &[&str], paths: &[&Path], limit: u64, deadline: Instant) -> Option<String> {
    let remaining = deadline.checked_duration_since(Instant::now())?;
    if remaining.as_millis() == 0 {
        return None;
    }
    let nix = option_env!("KEYVEIL_NIX_PROGRAM").unwrap_or("/run/current-system/sw/bin/nix");
    let mut child = Program::Timeout
        .command()
        .env_clear()
        .current_dir("/")
        .env("HOME", "/var/empty")
        .env("NIX_USER_CONF_FILES", "/dev/null")
        .env("NO_COLOR", "1")
        .arg("--signal=KILL")
        .arg(format!(
            "{}.{:03}s",
            remaining.as_secs(),
            remaining.subsec_millis()
        ))
        .arg(nix)
        .args([
            "--offline",
            "--extra-experimental-features",
            "nix-command",
            "--store",
            "daemon",
        ])
        .args(args)
        .args(paths)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut output = String::new();
    let read = child
        .stdout
        .take()?
        .take(limit + 1)
        .read_to_string(&mut output);
    if !child.wait().ok()?.success() || !read.is_ok_and(|count| count as u64 <= limit) {
        return None;
    }
    Some(output)
}

fn path_sizes(output: &str, root: &Path) -> Option<HashMap<String, u64>> {
    if !output.is_ascii()
        || output
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return None;
    }
    let mut sizes = HashMap::new();
    for line in output.lines() {
        let mut fields = line.split_whitespace();
        let path = fields.next()?;
        let size = fields.next()?;
        let (hash, name) = path.strip_prefix("/nix/store/")?.split_once('-')?;
        if fields.next().is_some()
            || hash.len() != 32
            || !hash
                .bytes()
                .all(|b| b"0123456789abcdfghijklmnpqrsvwxyz".contains(&b))
            || name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+-._?=".contains(&b))
            || !size.bytes().all(|b| b.is_ascii_digit())
            || sizes.insert(path.into(), size.parse().ok()?).is_some()
        {
            return None;
        }
    }
    sizes.contains_key(root.to_str()?).then_some(sizes)
}

fn size_changes(before: &HashMap<String, u64>, after: &HashMap<String, u64>) -> Option<(u64, u64)> {
    let mut added = 0_u64;
    let mut removed = 0_u64;
    for (path, size) in after {
        match before.get(path) {
            Some(old) if old != size => return None,
            Some(_) => (),
            None => added = added.checked_add(*size)?,
        }
    }
    for (path, size) in before {
        if !after.contains_key(path) {
            removed = removed.checked_add(*size)?;
        }
    }
    Some((added, removed))
}

fn sizes(current: &Path, target: &Path, deadline: Instant) -> Option<(u64, u64)> {
    if current == target {
        return Some((0, 0));
    }
    let args = ["path-info", "--recursive", "--size"];
    std::thread::scope(|scope| {
        let before = std::thread::Builder::new()
            .spawn_scoped(scope, || {
                path_sizes(&query(&args, &[current], SIZE_LIMIT, deadline)?, current)
            })
            .ok()?;
        let after = path_sizes(&query(&args, &[target], SIZE_LIMIT, deadline)?, target);
        size_changes(&before.join().ok()??, &after?)
    })
}

pub(crate) fn changes(target: &Path) -> Option<Comparison> {
    let current = fs::canonicalize(CURRENT).ok()?;
    if !valid_system(&current) || !valid_system(target) {
        return None;
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    let changes = diff::parse(&query(
        &["store", "diff-closures"],
        &[&current, target],
        LIMIT,
        deadline,
    )?)?;
    let size = sizes(&current, target, deadline);
    if fs::canonicalize(CURRENT).ok()? != current {
        return None;
    }
    Some(Comparison { changes, size })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "/nix/store/00000000000000000000000000000000-old";
    const NEW: &str = "/nix/store/11111111111111111111111111111111-new";
    const SHARED: &str = "/nix/store/22222222222222222222222222222222-shared";

    #[test]
    fn size_changes_count_only_paths_added_or_removed() {
        let old = path_sizes(&format!("{OLD} 1024\n{SHARED} 4096\n"), Path::new(OLD)).unwrap();
        let new = path_sizes(&format!("{SHARED} 4096\n{NEW} 2048\n"), Path::new(NEW)).unwrap();
        assert_eq!(size_changes(&old, &new), Some((2048, 1024)));
        assert_eq!(size_changes(&old, &old), Some((0, 0)));
        assert_eq!(size_changes(&new, &old), Some((1024, 2048)));
        let padded =
            path_sizes(&format!("{OLD}\t   1024\n{SHARED}\t4096\n"), Path::new(OLD)).unwrap();
        assert_eq!(padded, old);
    }

    #[test]
    fn size_output_rejects_duplicates_invalid_paths_sizes_and_missing_root() {
        for invalid in [
            String::new(),
            format!("{SHARED} 1\n"),
            format!("{OLD} 1\n{OLD} 1\n"),
            format!("{OLD} -1\n"),
            format!("{OLD} 1.5\n"),
            format!("{OLD} 18446744073709551616\n"),
            format!("{OLD} 1 KiB\n"),
            format!("{OLD} 1\n/nix/store/../../etc/passwd 8\n"),
            format!("{OLD} 1\n/nix/store/not-a-store-path 8\n"),
            format!("{OLD} 1\r\n"),
            format!("{OLD} 1\n\n"),
        ] {
            assert!(
                path_sizes(&invalid, Path::new(OLD)).is_none(),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn sizes_reject_overflow_and_inconsistent_shared_paths() {
        let old = path_sizes(&format!("{OLD} 1\n{SHARED} 4\n"), Path::new(OLD)).unwrap();
        let new = path_sizes(&format!("{NEW} 1\n{SHARED} 5\n"), Path::new(NEW)).unwrap();
        assert!(size_changes(&old, &new).is_none());
        let overflowing =
            path_sizes(&format!("{NEW} {}\n{SHARED} 1\n", u64::MAX), Path::new(NEW)).unwrap();
        let empty = std::collections::HashMap::new();
        assert!(size_changes(&empty, &overflowing).is_none());
        assert!(size_changes(&overflowing, &empty).is_none());
    }

    #[test]
    fn an_expired_budget_skips_queries_and_identical_roots_have_zero_change() {
        let expired = Instant::now() - Duration::from_secs(1);
        assert!(
            query(
                &["path-info", "--recursive", "--size"],
                &[Path::new(OLD)],
                SIZE_LIMIT,
                expired
            )
            .is_none()
        );
        assert_eq!(sizes(Path::new(OLD), Path::new(OLD), expired), Some((0, 0)));
    }

    #[test]
    #[ignore = "requires NixOS and the local Nix daemon"]
    fn reads_current_closure_sizes_without_activation() {
        let current = fs::canonicalize(CURRENT).unwrap();
        let output = query(
            &["path-info", "--recursive", "--size"],
            &[&current],
            SIZE_LIMIT,
            Instant::now() + Duration::from_secs(30),
        )
        .unwrap();
        let parsed = path_sizes(&output, &current).unwrap();
        assert!(parsed.contains_key(current.to_str().unwrap()));
    }

    #[test]
    #[ignore = "requires NixOS and a previous local generation"]
    fn reads_existing_systems_without_activation() {
        let current = fs::canonicalize(CURRENT).unwrap();
        let mut links = fs::read_dir("/nix/var/nix/profiles")
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry.file_name().to_str().is_some_and(|s| {
                    s.strip_prefix("system-")
                        .and_then(|s| s.strip_suffix("-link"))
                        .is_some_and(|n| n.parse::<u64>().is_ok())
                })
            })
            .map(|entry| entry.path())
            .collect::<Vec<_>>();
        links.sort();
        let previous = links
            .into_iter()
            .filter_map(|l| l.canonicalize().ok())
            .find(|path| *path != current)
            .unwrap();
        let same = changes(&current).unwrap();
        assert!(same.changes.is_empty());
        assert_eq!(same.size, Some((0, 0)));
        let different = changes(&previous).unwrap();
        assert!(different.size.is_some());
    }
}
