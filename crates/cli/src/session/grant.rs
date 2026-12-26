//! Each daemon permit is a single-use capability. Pin its inode before the
//! service acknowledges preparation, and keep the lock until it stops.
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        net::UnixStream,
    },
    path::{Path, PathBuf},
};
const DENIED: io::ErrorKind = io::ErrorKind::PermissionDenied;

pub(crate) struct Grant {
    file: fs::File,
    path: PathBuf,
    identity: (u64, u64),
}
impl Grant {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let file = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let meta = file.metadata()?;
        let grant = Self {
            file,
            path: path.to_owned(),
            identity: (meta.dev(), meta.ino()),
        };
        if !grant.matches(0) {
            return Err(DENIED.into());
        }
        Ok(grant)
    }

    fn matches(&self, len: u64) -> bool {
        fs::symlink_metadata(&self.path).is_ok_and(|m| {
            m.is_file()
                && m.nlink() == 1
                && m.uid() == rustix::process::geteuid().as_raw()
                && m.mode() & 0o077 == 0
                && m.len() == len
                && (m.dev(), m.ino()) == self.identity
        })
    }

    pub(crate) fn claim(&mut self) -> io::Result<()> {
        self.file.try_lock().map_err(|_| DENIED)?;
        if !self.matches(0) {
            return Err(DENIED.into());
        }
        self.file.write_all(b"L")
    }

    pub(crate) fn active(&self, socket: &mut UnixStream) -> bool {
        self.matches(1) && Self::connected(socket)
    }

    pub(crate) fn pending(&self, socket: &mut UnixStream) -> bool {
        self.unused() && Self::connected(socket)
    }

    pub(crate) fn unused(&self) -> bool {
        self.matches(0)
    }

    fn connected(socket: &mut UnixStream) -> bool {
        matches!(socket.read(&mut [0]), Err(e) if e.kind() == io::ErrorKind::WouldBlock)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn one_grant_cannot_be_committed_twice() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let attempt = || {
                let mut grant = Grant::open(file.path()).unwrap();
                barrier.wait();
                grant.claim().is_ok()
            };
            let first = scope.spawn(attempt);
            assert_ne!(attempt(), first.join().unwrap());
        });
        assert!(Grant::open(file.path()).is_err());
    }

    #[test]
    fn revocation_or_replacement_invalidates_prepared_and_committed_grants() {
        for started in [false, true] {
            let file = tempfile::NamedTempFile::new().unwrap();
            let mut grant = Grant::open(file.path()).unwrap();
            let (mut service, _client) = UnixStream::pair().unwrap();
            service.set_nonblocking(true).unwrap();
            if started {
                grant.claim().unwrap();
                assert!(grant.active(&mut service));
            }
            fs::remove_file(file.path()).unwrap();
            assert!(!grant.active(&mut service));
            let replacement =
                tempfile::NamedTempFile::new_in(file.path().parent().unwrap()).unwrap();
            replacement.persist(file.path()).unwrap();
            assert!(!grant.active(&mut service));
            assert!(grant.claim().is_err());
            assert_eq!(fs::metadata(file.path()).unwrap().len(), 0);
        }
    }

    #[test]
    fn links_and_lost_peer_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let file = tempfile::NamedTempFile::new_in(&dir).unwrap();
        let link = dir.path().join("link");
        symlink(file.path(), &link).unwrap();
        assert!(Grant::open(&link).is_err());
        fs::remove_file(&link).unwrap();
        fs::hard_link(file.path(), &link).unwrap();
        assert!(Grant::open(file.path()).is_err());
        fs::remove_file(link).unwrap();
        let mut grant = Grant::open(file.path()).unwrap();
        grant.claim().unwrap();
        let (mut worker, client) = UnixStream::pair().unwrap();
        worker.set_nonblocking(true).unwrap();
        assert!(grant.active(&mut worker));
        let _duplicate = client.try_clone().unwrap();
        client.shutdown(std::net::Shutdown::Both).unwrap();
        assert!(!grant.active(&mut worker));
    }
}
