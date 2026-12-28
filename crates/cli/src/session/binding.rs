//! Bind the literal presentation to the peer recovered by the terminal service.
//! The terminal recovers arguments locally and checks the presentation digest.
use super::{DENIED, Invocation, Path, fs, io};
use sha2::{Digest, Sha256};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PinFacts {
    file_dev: u64,
    file_ino: u64,
    file_ctime: i64,
    file_ctime_nsec: i64,
    file_len: u64,
    dir_dev: u64,
    dir_ino: u64,
}

impl PinFacts {
    pub fn digest(
        &self,
        inv: &Invocation,
        id: &str,
        cache: bool,
        deadline: u64,
    ) -> io::Result<[u8; 32]> {
        let mut hash = Sha256::new();
        serde_json::to_writer(
            &mut hash,
            &(
                id,
                cache,
                deadline,
                inv,
                self.file_dev,
                self.file_ino,
                self.file_ctime,
                self.file_ctime_nsec,
                self.file_len,
                self.dir_dev,
                self.dir_ino,
            ),
        )?;
        Ok(hash.finalize().into())
    }
}

pub(crate) struct Binding {
    pub deadline: u64,
    pub digest: [u8; 32],
    // Keep both objects alive until the commit, even after unlink.
    _pins: [fs::File; 2],
}

fn pin(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH)
        .open(path)
}

impl Binding {
    pub fn facts(&self) -> io::Result<PinFacts> {
        let file = self._pins[0].metadata()?;
        let dir = self._pins[1].metadata()?;
        Ok(PinFacts {
            file_dev: file.dev(),
            file_ino: file.ino(),
            file_ctime: file.ctime(),
            file_ctime_nsec: file.ctime_nsec(),
            file_len: file.len(),
            dir_dev: dir.dev(),
            dir_ino: dir.ino(),
        })
    }
    pub fn into_directory(self) -> fs::File {
        let [_, directory] = self._pins;
        directory
    }

    pub fn verify_target(inv: &Invocation) -> io::Result<()> {
        keyveil_core::executable::pin(&inv.executable).map(|_| ())
    }

    pub fn capture(inv: &Invocation, id: &str, cache: bool, deadline: u64) -> io::Result<Self> {
        let target = pin(&inv.executable)?;
        let cwd = pin(&inv.cwd)?;
        let file = target.metadata()?;
        let dir = cwd.metadata()?;
        if !file.is_file() || !dir.is_dir() {
            return Err(DENIED.into());
        }
        let mut binding = Self {
            deadline,
            digest: [0; 32],
            _pins: [target, cwd],
        };
        binding.digest = binding.facts()?.digest(inv, id, cache, deadline)?;
        Ok(binding)
    }

    pub fn matches(
        &self,
        inv: &Invocation,
        id: &str,
        cache: bool,
        deadline: u64,
    ) -> io::Result<()> {
        if Self::capture(inv, id, cache, deadline)?.digest != self.digest {
            return Err(DENIED.into());
        }
        Ok(())
    }

    pub fn verify_peer(&self, pid: i32) -> io::Result<()> {
        let actual = fs::metadata(format!("/proc/{pid}/cwd"))?;
        let expected = self._pins[1].metadata()?;
        if (actual.dev(), actual.ino()) != (expected.dev(), expected.ino()) {
            return Err(DENIED.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn serialized_pin_facts_reproduce_only_the_reviewed_invocation() {
        let inv = Invocation::parse(
            &["--impact", "test", "--", "/bin/sh", "", "a\nb"].map(String::from),
            std::env::current_dir().unwrap(),
        )
        .unwrap();
        let binding = Binding::capture(&inv, "id", true, 42).unwrap();
        let facts: PinFacts =
            serde_json::from_slice(&serde_json::to_vec(&binding.facts().unwrap()).unwrap())
                .unwrap();
        assert_eq!(facts.digest(&inv, "id", true, 42).unwrap(), binding.digest);
        let mut changed = inv.clone();
        changed.arguments.remove(0);
        assert_ne!(
            facts.digest(&changed, "id", true, 42).unwrap(),
            binding.digest
        );
        assert_ne!(facts.digest(&inv, "id", false, 42).unwrap(), binding.digest);
        assert_ne!(facts.digest(&inv, "id", true, 43).unwrap(), binding.digest);
    }

    #[test]
    fn final_launch_requires_a_root_managed_executable() {
        let invocation = |path: &Path| {
            Invocation::parse(
                &["--impact", "test", "--", path.to_str().unwrap()].map(String::from),
                std::env::current_dir().unwrap(),
            )
            .unwrap()
        };
        assert_eq!(
            Binding::verify_target(&invocation(&std::env::current_exe().unwrap()))
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        Binding::verify_target(&invocation(Path::new("/bin/sh"))).unwrap();
    }

    #[test]
    fn peer_must_recover_the_displayed_request_including_empty_arguments() {
        let cwd = std::env::current_dir().unwrap();
        let exe = std::env::current_exe().unwrap();
        let raw = format!(
            "keyveil\0sudo\0--impact\0test\0--\0{}\0\0a\nb\0\"\0",
            exe.display()
        );
        let inv = super::super::parse_invocation(&raw, cwd.clone()).unwrap();
        assert_eq!(inv.arguments, ["", "a\nb", "\""]);
        let proof = Binding::capture(&inv, "id", false, 42).unwrap();
        let matches = |inv, id, cache, deadline| proof.matches(inv, id, cache, deadline).is_ok();
        assert!(matches(&inv, "id", false, 42));
        assert!(!matches(&inv, "other", false, 42));
        assert!(!matches(&inv, "id", true, 42));
        assert!(!matches(&inv, "id", false, 43));
        let different = super::super::parse_invocation(&raw.replace("\0\0a", "\0a"), cwd).unwrap();
        assert!(!matches(&different, "id", false, 42));
    }

    #[test]
    fn file_link_directory_replacements_and_failed_stat_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("entry");
        let work = dir.path().join("work");
        fs::create_dir(&work).unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        fs::write(&a, b"a").unwrap();
        fs::write(&b, b"b").unwrap();
        symlink(&a, &path).unwrap();
        let inv = Invocation::parse(
            &["--impact", "test", "--", path.to_str().unwrap()].map(String::from),
            work.clone(),
        )
        .unwrap();
        let capture = || Binding::capture(&inv, "id", false, 42).unwrap();
        let proof = capture();
        fs::remove_file(&path).unwrap();
        assert!(proof.matches(&inv, "id", false, 42).is_err());
        symlink(&b, &path).unwrap();
        assert!(proof.matches(&inv, "id", false, 42).is_err());
        let proof = capture();
        fs::rename(&a, &b).unwrap();
        assert!(proof.matches(&inv, "id", false, 42).is_err());
        let proof = capture();
        fs::write(&b, b"longer").unwrap();
        assert!(proof.matches(&inv, "id", false, 42).is_err());
        let proof = capture();
        fs::rename(&work, dir.path().join("old")).unwrap();
        fs::create_dir(&work).unwrap();
        assert!(proof.matches(&inv, "id", false, 42).is_err());
    }
}
