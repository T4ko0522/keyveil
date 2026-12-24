use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use std::{
    collections::BTreeMap,
    fs, io,
    os::{fd::OwnedFd, unix::fs::MetadataExt},
    path::{Path, PathBuf},
};

#[derive(Default)]
pub struct Watcher {
    events: Option<OwnedFd>,
    retry: bool,
    seen: BTreeMap<PathBuf, (u64, u64, i64, i64)>,
}

impl Watcher {
    // Arm before scanning so a request published during another dialog is not lost.
    pub fn pending(&mut self, directory: &Path) -> io::Result<Vec<PathBuf>> {
        let events = inotify::init(CreateFlags::CLOEXEC)?;
        let flags = WatchFlags::ONLYDIR
            | WatchFlags::DONT_FOLLOW
            | WatchFlags::MOVE_SELF
            | WatchFlags::DELETE_SELF
            | WatchFlags::MOVED_TO;
        let watch = || {
            inotify::add_watch(
                &events,
                directory,
                flags | WatchFlags::DELETE | WatchFlags::MOVED_FROM | WatchFlags::CLOSE_WRITE,
            )
        };
        if let Err(error) = watch() {
            if error != rustix::io::Errno::NOENT {
                return Err(error.into());
            }
            // The system directory may only appear with the first password request.
            let parent = directory.parent().ok_or(io::ErrorKind::InvalidInput)?;
            inotify::add_watch(&events, parent, flags | WatchFlags::CREATE)?;
            if let Err(error) = watch() {
                if error != rustix::io::Errno::NOENT {
                    return Err(error.into());
                }
                self.seen.clear();
                self.events = Some(events);
                return Ok(Vec::new());
            }
        }
        self.events = Some(events);
        let entries = match fs::read_dir(directory) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.seen.clear();
                return Ok(Vec::new());
            }
            entries => entries?,
        };
        let mut current = BTreeMap::new();
        for entry in entries {
            let entry = entry?;
            if entry.file_name().as_encoded_bytes().starts_with(b"ask.")
                && let Ok(meta) = entry.metadata()
                && meta.is_file()
            {
                current.insert(
                    entry.path(),
                    (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
                );
            }
        }
        let pending = current
            .iter()
            .filter(|(path, id)| self.seen.get(*path) != Some(id))
            .map(|(path, _)| path.clone())
            .collect();
        self.seen = current;
        Ok(pending)
    }

    pub fn retry(&mut self, path: &Path) {
        self.seen.remove(path);
        self.retry = true;
    }

    pub fn wait(&mut self) -> io::Result<()> {
        let events = self.events.take().ok_or(io::ErrorKind::InvalidInput)?;
        // Any event, including overflow, calls for a full rescan.
        let timeout = std::mem::take(&mut self.retry).then_some(Timespec {
            tv_sec: 1,
            tv_nsec: 0,
        });
        poll(&mut [PollFd::new(&events, PollFlags::IN)], timeout.as_ref())?;
        Ok(())
    }
}
