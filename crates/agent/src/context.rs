use std::{
    io::{ErrorKind, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

pub(super) struct Context<'a> {
    pub pid: Option<u32>,
    pub cwd: Option<&'a Path>,
    pub lookup: &'a dyn Fn(&str) -> Option<String>,
}
impl Context<'_> {
    pub fn home(&self) -> Option<PathBuf> {
        self.get("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    }
    pub fn get(&self, key: &str) -> Option<String> {
        (self.lookup)(key)
    }
}

// A configuration path can be controlled by a project. Never block on a FIFO.
pub(super) fn read(path: &Path) -> Result<Option<Zeroizing<String>>, ()> {
    const LIMIT: u64 = 1024 * 1024;
    if !path.is_absolute() {
        return Err(());
    }
    let f = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    let meta = f.metadata().map_err(|_| ())?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(());
    }
    let mut data = Zeroizing::new(String::with_capacity(meta.len() as usize));
    f.take(LIMIT + 1)
        .read_to_string(&mut data)
        .map_err(|_| ())?;
    (data.len() <= LIMIT as usize)
        .then_some(Some(data))
        .ok_or(())
}
