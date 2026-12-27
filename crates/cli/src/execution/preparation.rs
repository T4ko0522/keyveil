//! Own preparation until it is collected, including cancellation and owner drop.
use super::{Reason, Sudo};

pub(super) enum Startup {
    Idle,
    Preparing(Preparation),
    Prepared(Sudo),
    Committed(Sudo),
}

pub(super) struct Preparation(Option<std::thread::JoinHandle<Result<Sudo, Reason>>>);
impl Preparation {
    pub(super) fn start(
        prepare: impl FnOnce() -> Result<Sudo, Reason> + Send + 'static,
    ) -> Result<Self, Reason> {
        std::thread::Builder::new()
            .name("sudo-prepare".into())
            .spawn(prepare)
            .map(|thread| Self(Some(thread)))
            .map_err(|_| Reason::Unavailable)
    }
    pub(super) fn finished(&self) -> bool {
        self.0.as_ref().is_some_and(|thread| thread.is_finished())
    }
    pub(super) fn take(&mut self) -> Result<Sudo, Reason> {
        self.0
            .take()
            .ok_or(Reason::Unavailable)?
            .join()
            .map_err(|_| Reason::Unavailable)?
    }
}
impl Drop for Preparation {
    fn drop(&mut self) {
        if let Ok(child) = self.take() {
            child.abandon();
        }
    }
}
