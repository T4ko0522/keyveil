//! Only the private renderer receives both Wayland and the answer socket.
use super::{
    Child, Target,
    authority::{Permit, connected, ready},
};
use keyveil_credentials::{
    display::RuneUi,
    managed::{
        DENIED, Role,
        dialog::{self, Answer, Dialog},
        wire,
    },
    pinentry::Ui,
};
use keyveil_daemon::{CREDENTIAL_LEASE, logind::DisplaySession};
use rustix::{
    event::PollFlags,
    net::sockopt::socket_peercred,
    process::{geteuid, getppid},
};
use std::{
    env,
    io::{self, Read, Write},
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    process::{Command, Stdio},
    time::Duration,
};

pub(super) struct Renderer {
    child: Child,
    guard: DisplaySession,
    recipient: UnixStream,
    control: UnixStream,
    permit: Permit,
}

impl Renderer {
    pub(super) fn start(target: &Target, recipient: UnixStream) -> io::Result<Self> {
        let (display, guard) = target.display()?;
        let (control, worker) = UnixStream::pair()?;
        control.set_write_timeout(Some(Duration::from_secs(1)))?;
        let mut command = Command::new(env::current_exe()?);
        command
            .args(["render", target.role.name()])
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY")
            .env("WAYLAND_SOCKET", display.as_raw_fd().to_string())
            .stdin(OwnedFd::from(worker))
            .stdout(OwnedFd::from(recipient.try_clone()?))
            .stderr(Stdio::null());
        let child = super::spawn(command, display)?;
        Ok(Self {
            child,
            guard,
            recipient,
            control,
            permit: Permit::default(),
        })
    }
    /// The last check and the one permitted write are on this connection's
    /// owner thread. A denial or an interrupted write retires the permit too.
    pub(super) fn tick(&mut self, active: impl Fn(&UnixStream) -> bool) -> io::Result<bool> {
        if self.child.0.try_wait()?.is_some()
            || !connected(&self.recipient)
            || !connected(&self.control)
        {
            return Ok(false);
        }
        if !self.guard.active() || !active(&self.recipient) {
            return Ok(false);
        }
        if ready(&self.control, PollFlags::IN)?.contains(PollFlags::IN) {
            let mut request = [0];
            self.control.read_exact(&mut request)?;
            if request != *b"R"
                || !self
                    .permit
                    .consume(self.guard.active() && active(&self.recipient))
            {
                return Err(DENIED.into());
            }
            self.control.write_all(b"Y")?;
        }
        Ok(true)
    }
}

pub(super) fn run(role: Role) -> io::Result<()> {
    role.require_owner()?;
    let mut control = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    let owner = socket_peercred(&control)?;
    if owner.uid != geteuid() || Some(owner.pid) != getppid() {
        return Err(DENIED.into());
    }
    let mut recipient = UnixStream::from(io::stdout().as_fd().try_clone_to_owned()?);
    if socket_peercred(&recipient)?.uid != geteuid() {
        return Err(DENIED.into());
    }
    for socket in [&control, &recipient] {
        socket.set_read_timeout(Some(Duration::from_secs(2)))?;
        socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    }
    let mut ui = RuneUi::new(
        CREDENTIAL_LEASE.into(),
        Default::default(),
        Default::default(),
    );
    let answer = match (role, wire::read::<Dialog>(&mut recipient)?) {
        (Role::Gpg, Dialog::Input(prompt)) => Answer::Input(ui.input(prompt).ok_or(DENIED)?),
        (Role::Gpg, Dialog::Confirm(prompt)) => {
            if !ui.confirm(prompt) {
                return Err(DENIED.into());
            }
            Answer::Accepted
        }
        (Role::Gpg, Dialog::Message(prompt)) => {
            if !ui.message(prompt) {
                return Err(DENIED.into());
            }
            Answer::Accepted
        }
        (Role::Gpg, Dialog::Blocked(prompt)) => {
            ui.blocked(prompt);
            return Ok(());
        }
    };
    control.write_all(b"R")?;
    let mut granted = [0];
    control.read_exact(&mut granted)?;
    if granted != *b"Y" || !connected(&control) {
        return Err(DENIED.into());
    }
    dialog::deliver(&mut recipient, answer)?;
    ui.response_sent();
    Ok(())
}
