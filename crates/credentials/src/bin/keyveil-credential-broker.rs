//! A system-owned process manages a single operation and its private dialogs.
#[path = "broker/authority.rs"]
mod authority;
#[path = "broker/channel.rs"]
mod channel;
#[path = "broker/git.rs"]
mod git;
#[path = "broker/gpg.rs"]
mod gpg;
#[path = "broker/render.rs"]
mod render;
#[path = "broker/ssh.rs"]
mod ssh;
#[path = "broker/sudo.rs"]
mod sudo;
use keyveil_credentials::{
    managed::{DENIED, Event, LIMIT, Operation, Role, wire},
    memory,
};
use keyveil_daemon::{
    logind::{DisplaySession, DisplayTarget},
    streams,
};
use rustix::{net::sockopt::socket_peercred, process::geteuid};
use std::{
    env, fs, io,
    os::{
        fd::{AsFd, AsRawFd},
        unix::{
            net::{UnixListener, UnixStream},
            process::{CommandExt, ExitStatusExt},
        },
    },
    process::{self, ExitCode},
    thread,
    time::{Duration, Instant},
};

struct Child(process::Child);
impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Expose just this descriptor in the child. Keep the owning handle alive
/// until after spawn so the descriptor number cannot be recycled.
fn spawn(mut command: process::Command, handle: impl AsFd) -> io::Result<Child> {
    let fd = handle.as_fd().as_raw_fd();
    if fd <= 2 {
        return Err(DENIED.into());
    }
    // SAFETY: fcntl is async-signal-safe. No state in the parent is changed.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.spawn().map(Child)
}

struct Target {
    role: Role,
    uid: u32,
    display: DisplayTarget,
}

impl Target {
    fn display(&self) -> io::Result<(UnixStream, DisplaySession)> {
        self.display.connect(self.uid)
    }

    fn serve(&self) -> io::Result<()> {
        self.role.require_owner()?;
        let mut caller = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
        let origin = socket_peercred(&caller)?;
        if self.uid == 0 || self.uid == geteuid().as_raw() || origin.uid.as_raw() != self.uid {
            return Err(DENIED.into());
        }
        let peer = authority::Process::new(origin.pid.as_raw_nonzero().get() as u32)?;
        caller.set_read_timeout(Some(Duration::from_secs(2)))?;
        caller.set_write_timeout(Some(Duration::from_secs(2)))?;
        if self.role == Role::Sudo {
            return sudo::serve(self, caller, peer);
        }
        let operation = wire::read::<Operation>(&mut caller)?;
        let (input, output) = streams::receive_fds(&caller)?;
        if let (Role::Git, Operation::Git(op)) = (self.role, &operation) {
            return git::serve(self, caller, peer, op, input, output);
        }
        if let (Role::Ssh, Operation::Ssh(op)) = (self.role, &operation) {
            return ssh::serve(self, caller, peer, op, input, output);
        }
        let (input, output) = (input.into(), output.into());
        if self.role != Role::Gpg {
            return Err(DENIED.into());
        }
        let (_display, guard) = self.display()?;
        let deadline = Instant::now() + LIMIT;
        let active = || {
            guard.active()
                && peer.live()
                && authority::connected(&caller)
                && Instant::now() < deadline
        };
        if !active() {
            return Err(DENIED.into());
        }

        // One systemd instance per issuer, MaxConnections=1. A crashed or
        // completed operation cannot leave any listening capability behind.
        let path = self.role.socket();
        match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => (),
        }
        let listener = UnixListener::bind(&path)?;
        listener.set_nonblocking(true)?;
        let (mut source, mut child) = match (self.role, operation) {
            (Role::Gpg, Operation::Gpg(op)) => {
                gpg::Agent::start(op, input, output, active, &guard)?
            }
            _ => return Err(DENIED.into()),
        };
        let operation = authority::Process::new(child.0.id())?;
        let mut renderer = None::<(render::Renderer, UnixStream)>;
        let mut pending = None::<(UnixStream, Instant)>;
        let mut replies = caller.try_clone()?;
        loop {
            if !active() || !source.live() {
                return Err(DENIED.into());
            }
            let exit = child.0.try_wait()?;
            source.update(&mut replies, exit.is_some())?;
            if let Some(exit) = exit {
                if !active() || !source.live() {
                    return Err(DENIED.into());
                }
                let code = exit
                    .code()
                    .unwrap_or_else(|| 128 + exit.signal().unwrap_or(1))
                    as u8;
                return wire::send(&mut replies, &Event::Exit(code));
            }
            if let Some((ui, adapter)) = renderer.as_mut()
                && (!authority::connected(adapter)
                    || !source.authorized(adapter)
                    || ui
                        .tick(
                            || guard.revalidate(),
                            || {
                                active()
                                    && operation.live()
                                    && source.authorized(adapter)
                                    && authority::connected(adapter)
                            },
                        )?
                        .is_some())
            {
                renderer.take();
            }
            if renderer.is_none() {
                if pending.is_none() {
                    match listener.accept() {
                        Ok((socket, _)) => pending = Some((socket, Instant::now())),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                        Err(e) => return Err(e),
                    }
                }
                if let Some((socket, received)) = pending.take() {
                    if source.authorized(&socket) {
                        renderer = Some((
                            render::Renderer::for_operation(self, &guard, &socket, "")?,
                            socket,
                        ));
                    } else if received.elapsed() < Duration::from_secs(1)
                        && authority::connected(&socket)
                    {
                        // The private agent connection and GPG's status pipe
                        // can become readable in either order.
                        pending = Some((socket, received));
                    }
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn run() -> io::Result<()> {
    memory::protect()?;
    let args: Vec<_> = env::args().skip(1).collect();
    let role = |name: &str| match name {
        "git" => Ok(Role::Git),
        "gpg" => Ok(Role::Gpg),
        "sudo" => Ok(Role::Sudo),
        "ssh" => Ok(Role::Ssh),
        _ => Err(DENIED),
    };
    match args.as_slice() {
        [mode, name] if mode == "render" => render::run(role(name)?),
        [mode, uid, selector, endpoint] => Target {
            role: role(mode)?,
            uid: uid.parse().map_err(|_| DENIED)?,
            display: DisplayTarget::parse(selector, endpoint)?,
        }
        .serve(),
        _ => Err(DENIED.into()),
    }
}
fn main() -> ExitCode {
    if run().is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
