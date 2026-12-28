//! Authorize a direct write to the original privileged sudo reader.
//! The private verifier inspects procfs. Only this unprivileged UID owns the UI.
use super::{
    Target,
    authority::{self, Process},
    render::Renderer,
};
use keyveil_credentials::managed::{DENIED, Event, LIMIT, wire};
use keyveil_daemon::streams;
use rustix::{event::PollFlags, net::sockopt::socket_peercred};
use std::{
    fs::File,
    io::{self, Read},
    os::{fd::AsFd, unix::net::UnixStream},
    thread,
    time::{Duration, Instant},
};

fn verify(caller: &UnixStream, response: &File) -> io::Result<u32> {
    let mut service = UnixStream::connect("/run/keyveil-sudo-source.sock")?;
    let owner = socket_peercred(&service)?;
    if !owner.uid.is_root() || owner.pid.as_raw_nonzero().get() != 1 {
        return Err(DENIED.into());
    }
    let timeout = Some(Duration::from_secs(2));
    service.set_write_timeout(timeout)?;
    service.set_read_timeout(timeout)?;
    streams::send_pair(&service, caller.as_fd(), response.as_fd())?;
    let mut pid = [0; 4];
    service.read_exact(&mut pid)?;
    Ok(u32::from_be_bytes(pid))
}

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
