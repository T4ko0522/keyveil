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
    control: UnixStream,
    permit: Permit,
}

impl Renderer {
    pub(super) fn sudo(target: &Target, recipient: &impl AsFd) -> io::Result<Self> {
        if target.role != Role::Sudo {
            return Err(DENIED.into());
        }
        Self::spawn(Role::Sudo, recipient, "", target.display()?)
    }

    pub(super) fn for_operation(
        target: &Target,
        operation: &DisplaySession,
        recipient: &impl AsFd,
        title: &str,
    ) -> io::Result<Self> {
        let connection = target.display()?;
        if !operation.permits_dialog(&connection.1) {
            return Err(DENIED.into());
        }
        Self::spawn(target.role, recipient, title, connection)
    }

    fn spawn(
        role: Role,
        recipient: &impl AsFd,
        title: &str,
        (display, guard): (UnixStream, DisplaySession),
    ) -> io::Result<Self> {
        let (mut control, worker) = UnixStream::pair()?;
        control.set_write_timeout(Some(Duration::from_secs(1)))?;
        let mut command = Command::new(env::current_exe()?);
        command
            .args([
                "render",
                match role {
                    Role::Git => "git",
                    Role::Gpg => "gpg",
                    Role::Sudo => "sudo",
                    Role::Ssh => "ssh",
                },
            ])
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY")
            .env("WAYLAND_SOCKET", display.as_raw_fd().to_string())
            .stdin(OwnedFd::from(worker))
            .stdout(recipient.as_fd().try_clone_to_owned()?)
            .stderr(Stdio::null());
        let child = super::spawn(command, display)?;
        wire::send(&mut control, &title)?;
        Ok(Self {
            child,
            guard,
            control,
            permit: Permit::default(),
        })
    }
    /// The last check and the one permitted write are on this connection's
    /// owner thread. A denial or an interrupted write retires the permit too.
    pub(super) fn tick(
        &mut self,
        verify_issuer: impl FnOnce() -> bool,
        live: impl FnOnce() -> bool,
    ) -> io::Result<Option<std::process::ExitStatus>> {
        if let Some(exit) = self.child.0.try_wait()? {
            return Ok(Some(exit));
        }
        if !self.guard.active() {
            return Err(DENIED.into());
        }
        if connected(&self.control) && ready(&self.control, PollFlags::IN)?.contains(PollFlags::IN)
        {
            let mut request = [0];
            self.control.read_exact(&mut request)?;
            if request != *b"R"
                || !self.permit.consume(
                    verify_issuer,
                    || self.guard.revalidate(),
                    || live() && self.guard.active() && connected(&self.control),
                )
            {
                return Err(DENIED.into());
            }
            self.control.write_all(b"Y")?;
        }
        Ok(None)
    }
}

pub(super) fn run(role: Role) -> io::Result<()> {
    role.require_owner()?;
    let mut control = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    let owner = socket_peercred(&control)?;
    if owner.uid != geteuid() || Some(owner.pid) != getppid() {
        return Err(DENIED.into());
    }
    let timeouts = |s: &UnixStream| -> io::Result<()> {
        s.set_read_timeout(Some(Duration::from_secs(3)))?;
        s.set_write_timeout(Some(Duration::from_secs(2)))
    };
    timeouts(&control)?;
    let title = wire::read::<String>(&mut control)?;
    let mut ui = RuneUi::new(
        CREDENTIAL_LEASE.into(),
        Default::default(),
        Default::default(),
    );
    if role == Role::Sudo {
        use keyveil_credentials::{askpass, memory};
        let mut pipe = memory::response_file()?;
        let answer = ui
            .askpass_input(askpass::Source::Sudo, "sudo")
            .ok_or(DENIED)?;
        grant(&mut control)?;
        askpass::respond(answer, &mut pipe).map_err(|_| DENIED)?;
        ui.response_sent();
        return Ok(());
    }
    let mut recipient = UnixStream::from(io::stdout().as_fd().try_clone_to_owned()?);
    if socket_peercred(&recipient)?.uid != geteuid() {
        return Err(DENIED.into());
    }
    timeouts(&recipient)?;
    let answer = match (role, wire::read::<Dialog>(&mut recipient)?) {
        (Role::Git, field @ (Dialog::GitUsername | Dialog::GitPassword)) if !title.is_empty() => {
            let label = match field {
                Dialog::GitUsername => "Username",
                _ => "Password / token",
            };
            Answer::Input(
                ui.askpass_input(
                    keyveil_credentials::askpass::Source::Git,
                    &format!("{title}\n{label}"),
                )
                .ok_or(DENIED)?,
            )
        }
        (Role::Ssh, Dialog::Password(prompt)) => Answer::Input(
            ui.askpass_input(
                keyveil_credentials::askpass::Source::Ssh,
                &format!("{title}\n{prompt}"),
            )
            .ok_or(DENIED)?,
        ),
        (Role::Ssh, Dialog::Confirmation(prompt)) => {
            if !keyveil_credentials::askpass::Ui::confirm(&mut ui, &format!("{title}\n{prompt}")) {
                return Err(DENIED.into());
            }
            Answer::Accepted
        }
        (Role::Ssh, Dialog::Notice(prompt)) => {
            ui.ssh_notification(&prompt, || !connected(&recipient));
            return Ok(());
        }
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
        _ => return Err(DENIED.into()),
    };
    grant(&mut control)?;
    dialog::deliver(&mut recipient, answer)?;
    ui.response_sent();
    Ok(())
}

fn grant(control: &mut UnixStream) -> io::Result<()> {
    control.write_all(b"R")?;
    let mut granted = [0];
    control.read_exact(&mut granted)?;
    if granted != *b"Y" || !connected(control) {
        return Err(DENIED.into());
    }
    Ok(())
}
