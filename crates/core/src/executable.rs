//! Root-managed paths for privileged launches and protected configuration.
use std::{
    fs::{self, File},
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
};

/// Pin a regular executable whose pathname and contents cannot be changed by
/// an unprivileged local account. Root-managed symlinks are permitted only
/// when every directory and destination also satisfies this policy.
pub fn pin(path: &Path) -> io::Result<File> {
    walk(path, 0, Use::Execute)
}

/// Open a regular file after checking the ownership of its entire path.
pub fn open_config(path: &Path) -> io::Result<File> {
    walk(path, 0, Use::Read)
}

#[derive(Clone, Copy)]
enum Use {
    Execute,
    Read,
}

fn denied<T>() -> io::Result<T> {
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        "file and path must be root-managed",
    ))
}

fn directory(uid: u32, mode: u32) -> bool {
    // A root-owned sticky directory also prevents replacement of its
    // existing root-owned children (including entries in /nix/store).
    uid == 0 && (mode & 0o022 == 0 || mode & 0o1000 != 0)
}

fn walk(path: &Path, links: usize, usage: Use) -> io::Result<File> {
    if !path.is_absolute() || links > 40 {
        return denied();
    }
    let mut current = PathBuf::from("/");
    let root = fs::symlink_metadata(&current)?;
    if !root.is_dir() || !directory(root.uid(), root.mode()) {
        return denied();
    }
    let mut parts = path.components().peekable();
    while let Some(part) = parts.next() {
        match part {
            Component::RootDir | Component::CurDir => continue,
            Component::ParentDir => {
                current.pop();
                continue;
            }
            Component::Normal(name) => current.push(name),
            Component::Prefix(_) => return denied(),
        }
        let metadata = fs::symlink_metadata(&current)?;
        if metadata.uid() != 0 {
            return denied();
        }
        if metadata.is_symlink() {
            let destination = fs::read_link(&current)?;
            current.pop();
            current.push(destination);
            for suffix in parts {
                current.push(suffix);
            }
            return walk(&current, links + 1, usage);
        }
        if parts.peek().is_some() {
            if !metadata.is_dir() || !directory(metadata.uid(), metadata.mode()) {
                return denied();
            }
        } else {
            if !metadata.is_file()
                || metadata.mode() & 0o022 != 0
                || (matches!(usage, Use::Execute) && metadata.mode() & 0o111 == 0)
            {
                return denied();
            }
            let flags = match usage {
                Use::Execute => libc::O_PATH,
                Use::Read => libc::O_NONBLOCK | libc::O_NOCTTY,
            };
            let file = File::options()
                .read(true)
                .custom_flags(flags | libc::O_NOFOLLOW)
                .open(current)?;
            let pinned = file.metadata()?;
            if !pinned.is_file()
                || pinned.uid() != 0
                || pinned.mode() & 0o022 != 0
                || (matches!(usage, Use::Execute) && pinned.mode() & 0o111 == 0)
                || (pinned.dev(), pinned.ino()) != (metadata.dev(), metadata.ino())
            {
                return denied();
            }
            return Ok(file);
        }
    }
    denied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_managed_data_is_readable_but_not_executable() {
        use std::io::Read;
        let path = Path::new("/etc/os-release");
        assert!(pin(path).is_err());
        let mut file = open_config(path).unwrap();
        file.read_exact(&mut [0]).unwrap();
        assert!(open_config(&std::env::current_exe().unwrap()).is_err());
    }

    #[test]
    fn user_owned_executable_is_rejected() {
        assert_eq!(
            pin(&std::env::current_exe().unwrap()).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn root_managed_system_executable_is_accepted() {
        let path = Path::new("/bin/sh");
        let pinned = pin(path).unwrap();
        let expected = fs::metadata(path).unwrap();
        assert_eq!(
            (
                pinned.metadata().unwrap().dev(),
                pinned.metadata().unwrap().ino()
            ),
            (expected.dev(), expected.ino())
        );
    }

    #[test]
    fn root_directory_and_relative_paths_are_rejected() {
        for path in ["/", ".", "bin/sh"] {
            assert_eq!(
                pin(Path::new(path)).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }
    }

    #[test]
    fn user_owned_link_to_a_system_executable_is_rejected() {
        let link = std::env::temp_dir().join(format!(
            "keyveil-executable-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::os::unix::fs::symlink("/bin/sh", &link).unwrap();
        let result = pin(&link);
        fs::remove_file(link).unwrap();
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn root_owned_sticky_directories_protect_existing_root_owned_children() {
        assert!(directory(0, 0o755));
        assert!(directory(0, 0o1775));
        assert!(directory(0, 0o1777));
        assert!(!directory(0, 0o775));
        assert!(!directory(0, 0o777));
        assert!(!directory(1000, 0o555));
        assert!(!directory(1000, 0o1777));
    }
}
