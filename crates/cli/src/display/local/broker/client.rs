//! Adapt the existing request owner to a display outside the caller's UID.
use super::{
    super::{LocalPanel, Snapshot, UiEffect, UiEvent},
    submission::Submission,
    wire::{self, Reply, Request},
};
use crate::request::PanelEvent;
use std::{
    io,
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::mpsc::{self, Sender},
    time::{Duration, Instant},
};

type Call = Box<dyn FnOnce(&mut UnixStream) -> io::Result<()> + Send>;
pub(in crate::display::local) struct Remote(Sender<Call>);

pub(in crate::display::local) fn open(
    submission: Submission,
    events: Sender<PanelEvent<Remote>>,
) -> io::Result<()> {
    let uid = rustix::process::getuid().as_raw();
    let mut socket = UnixStream::connect(format!("/run/keyveil-sudo-{uid}.sock"))?;
    // The listening socket belongs to the system manager, even with Accept=yes.
    let peer = rustix::net::sockopt::socket_peercred(&socket)?;
    if !peer.uid.is_root() || peer.pid.as_raw_nonzero().get() != 1 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    socket.set_read_timeout(Some(Duration::from_secs(6)))?;
    wire::write(&mut socket, &submission)?;
    if !matches!(wire::read(&mut socket)?, Reply::Ready) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let (tx, rx) = mpsc::channel();
    let stop = socket.try_clone()?;
    events
        .send(PanelEvent::Ready {
            panel: Remote(tx),
            close: Box::new(move || {
                let _ = stop.shutdown(Shutdown::Write);
            }),
        })
        .map_err(|_| io::ErrorKind::BrokenPipe)?;
    for call in rx {
        call(&mut socket)?;
    }
    // Do not relinquish the display lease until the service closes its end.
    let _ = socket.shutdown(Shutdown::Write);
    io::copy(&mut socket, &mut io::sink())?;
    Ok(())
}

impl Remote {
    fn request(&self, request: Request, callback: impl FnOnce(Reply) -> bool + Send + 'static) {
        let _ = self.0.send(Box::new(move |socket| {
            wire::write(socket, &request)?;
            if !callback(wire::read(socket)?) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok(())
        }));
    }
}

impl LocalPanel for Remote {
    fn snapshot(&self, reply: Sender<Snapshot>, update: Option<Option<keyveil_daemon::Status>>) {
        self.request(Request::Inspect(update.flatten()), move |response| {
            let Reply::Snapshot(value) = response else {
                return false;
            };
            reply.send(value).is_ok()
        });
    }

    fn present(&self, generation: u64, reply: Sender<UiEvent>) {
        self.request(Request::Present(generation), move |response| {
            let Reply::Presented(shown) = response else {
                return false;
            };
            let event = if shown {
                UiEvent::Presented {
                    generation,
                    received_at: Instant::now(),
                }
            } else {
                UiEvent::FrameRejected(generation)
            };
            reply.send(event).is_ok()
        });
    }

    fn commit(&self, generation: u64, terminal: i32) -> io::Result<bool> {
        let (reply, result) = mpsc::channel();
        self.request(Request::Commit {generation, terminal}, move |response| {
            matches!(response, Reply::Committed(valid) if reply.send(valid).is_ok())
        });
        result
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| io::ErrorKind::BrokenPipe.into())
    }

    fn render(&self, effect: UiEffect, reply: Sender<UiEvent>) {
        let request = match effect {
            UiEffect::Focus => Request::Focus,
            UiEffect::ShowRunning => Request::Running,
            UiEffect::ShowResult(view) => Request::Finished(view),
            _ => unreachable!("handled by the request owner"),
        };
        self.request(request, move |response| {
            if !matches!(response, Reply::Rendered) {
                return false;
            }
            if effect == UiEffect::ShowRunning {
                let _ = reply.send(UiEvent::RunningPresented(Instant::now()));
            }
            true
        });
    }
}
