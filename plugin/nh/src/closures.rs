use crate::diff;
use keyveil_agent::preview::PackageChange;
use keyveil_core::host::Program;
use std::{fs, io::Read, os::unix::fs::MetadataExt, path::Path, process::Stdio};

const CURRENT: &str = "/run/current-system";
const LIMIT: u64 = 64 * 1024;

fn valid_system(path: &Path) -> bool {
    let valid = |m: &fs::Metadata| m.uid() == 0 && m.mode() & 0o022 == 0;
    path.parent() == Some(Path::new("/nix/store"))
        && fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && valid(&m))
        && fs::metadata(path.join("nixos-version")).is_ok_and(|m| m.is_file() && valid(&m))
        && fs::metadata(path.join("bin/switch-to-configuration"))
            .is_ok_and(|m| m.is_file() && valid(&m) && m.mode() & 0o111 != 0)
}

pub(crate) fn changes(target: &Path) -> Option<Vec<PackageChange>> {
    let current = fs::canonicalize(CURRENT).ok()?;
    if !valid_system(&current) || !valid_system(target) {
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
        .args([
            "--signal=KILL",
            "30s",
            nix,
            "--offline",
            "--extra-experimental-features",
            "nix-command",
            "--store",
            "daemon",
            "store",
            "diff-closures",
        ])
        .arg(&current)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut output = String::new();
    let read = child
        .stdout
        .take()?
        .take(LIMIT + 1)
        .read_to_string(&mut output);
    if !child.wait().ok()?.success()
        || read.ok()? as u64 > LIMIT
        || fs::canonicalize(CURRENT).ok()? != current
    {
        return None;
    }
    diff::parse(&output)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(changes(&current).unwrap().is_empty());
        assert!(changes(&previous).is_some());
    }
}
