//! Authorize a direct write to the original privileged sudo reader.
//! The private verifier inspects procfs. Only this unprivileged UID owns the UI.
use super::{
    Target,
    authority::{self, Process},
    render::Renderer,
};
use keyveil_credentials::managed::sudo::verify;
use keyveil_credentials::managed::{DENIED, Event, LIMIT, wire};
use keyveil_daemon::streams;
use rustix::event::PollFlags;
use std::{
    fs::File,
    io,
    os::unix::net::UnixStream,
    thread,
    time::{Duration, Instant},
};

pub(super) fn serve(target: &Target, mut caller: UnixStream, peer: Process) -> io::Result<()> {
    let response = File::from(streams::receive_one(&caller)?);
    let parent = verify(&caller, &response)?;
    let sudo = Process::new(parent)?;
    let expires = Instant::now() + LIMIT;
    let active = || {
        peer.live()
            && sudo.live()
            && authority::connected(&caller)
            && authority::ready(&response, PollFlags::empty()).is_ok_and(|e| e.is_empty())
            && Instant::now() < expires
    };
    if !active() {
        return Err(DENIED.into());
    }
    let mut ui = Renderer::start(target, &response)?;
    loop {
        if !active() {
            return Err(DENIED.into());
        }
        if let Some(exit) =
            ui.tick(|| verify(&caller, &response).ok() == Some(parent) && active())?
        {
            let code = u8::from(!exit.success());
            return wire::send(&mut caller, &Event::Exit(code));
        }
        thread::sleep(Duration::from_millis(10));
    }
}
