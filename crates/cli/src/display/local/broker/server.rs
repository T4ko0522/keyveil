//! Rune and its one-use authorization run as the same dedicated UID.
use super::{
    super::{Snapshot, TICK, status},
    gate::Gate,
    password::{self, Password, Response},
    submission::Submission,
    wire::{self, Reply, Request},
};
use crate::{
    request::{PanelEvent, with_panel},
    session,
};
use keyveil_daemon::{
    Launch,
    logind::{DisplaySession, DisplayTarget},
};
use keyveil_overlay::{CredentialAnswer, Scene, ui};
use rustix::{
    net::sockopt::socket_peercred,
    process::{getsid, getuid},
};
use std::{
    env, io,
    os::{
        fd::{AsFd, OwnedFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

const DENIED: io::ErrorKind = io::ErrorKind::PermissionDenied;
const TIMEOUT: Duration = Duration::from_secs(5);

// Re-exec with the system-provided endpoint. The second entry verifies
// the actual Wayland socket before Rune consumes it.
pub(crate) fn start(uid: &str, target: DisplayTarget) -> io::Result<()> {
    let client = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    check_owner(&client, uid)?;
    let (selector, endpoint) = target.open_for_exec()?;
    Err(Command::new(env::current_exe()?)
        .args(["sudo-display", uid, selector])
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .env("WAYLAND_SOCKET", "0")
        .stdin(Stdio::from(OwnedFd::from(endpoint)))
        .stdout(Stdio::from(OwnedFd::from(client)))
        .exec())
}

fn check_owner(client: &UnixStream, uid: &str) -> io::Result<u32> {
    let user = uid.parse::<u32>().map_err(|_| DENIED)?;
    if user == 0
        || user == getuid().as_raw()
        || session::broker_uid()? != getuid().as_raw()
        || socket_peercred(client)?.uid.as_raw() != user
    {
        return Err(DENIED.into());
    }
    Ok(user)
}

pub(crate) fn serve(uid: &str, selector: &str) -> io::Result<()> {
    keyveil_credentials::memory::protect()?;
    let mut client = UnixStream::from(io::stdout().as_fd().try_clone_to_owned()?);
    let user = check_owner(&client, uid)?;
    let endpoint = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    let (display, guard) = DisplaySession::from_endpoint(endpoint, user, selector)?;
    // WAYLAND_SOCKET=0 must refer to the authenticated FD, including when a
    // private connector handed it to us after exec.
    rustix::stdio::dup2_stdin(&display)?;
    let peer = socket_peercred(&client)?;
    let presenter = peer.pid.as_raw_nonzero().get();
    let sid = getsid(Some(peer.pid))?.as_raw_nonzero().get();
    client.set_read_timeout(Some(Duration::from_secs(2)))?;
    client.set_write_timeout(Some(Duration::from_secs(1)))?;
    let submission = wire::read::<Submission>(&mut client)?;
    let expected = submission.sudo_invocation();
    let (launch, state) = submission.open(crate::now_ms(), presenter, sid)?;
    let password = Password::new(expected, state.allows_sudo_password());
    let mut broker = Broker {
        user,
        origin: Instant::now(),
        gate: Gate::new(launch.cache),
        launch,
        delivered: None,
        password: Some(password),
        finished: false,
    };
    with_panel(state, Default::default(), move |open, panels| {
        open.send(()).map_err(|_| DENIED)?;
        let PanelEvent::Ready { panel, close } =
            panels.recv_timeout(TIMEOUT).map_err(|_| DENIED)?
        else {
            return Err(DENIED.into());
        };
        let result = broker.run(&mut client, &guard, panel);
        broker.delivered.take();
        close();
        result
    })?
}

struct Broker {
    user: u32,
    origin: Instant,
    gate: Gate,
    launch: Launch,
    delivered: Option<UnixStream>,
    password: Option<Password>,
    finished: bool,
}

impl Broker {
    fn elapsed(&self) -> u64 {
        self.origin.elapsed().as_millis() as u64
    }

    fn run(
        &mut self,
        client: &mut UnixStream,
        guard: &DisplaySession,
        panel: ui::Panel,
    ) -> io::Result<()> {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let deadline = self.launch.deadline_ms;
        let valid = || guard.active() && crate::now_ms() < deadline;
        let authorize = || guard.revalidate() && crate::now_ms() < deadline;
        if !valid() {
            return Err(DENIED.into());
        }
        wire::write(client, &Reply::Ready)?;
        let mut last_inspection = Instant::now();
        loop {
            let mut watch = [PollFd::new(&*client, PollFlags::IN | PollFlags::RDHUP)];
            poll(
                &mut watch,
                Some(&Timespec::try_from(TICK).map_err(|_| DENIED)?),
            )?;
            let events = watch[0].revents();
            if !valid() {
                return Err(DENIED.into());
            }
            if !(events - PollFlags::IN).is_empty() {
                return Ok(());
            }
            // A silent or stalled submitter must not keep a dismissed UI's
            // connection to the terminal alive.
            if !self.finished && last_inspection.elapsed() >= TICK {
                self.inspect(&panel, None, || authorize() && password::connected(client))?;
                last_inspection = Instant::now();
            }
            if events.is_empty() {
                continue;
            }
            let request = wire::control(client)?;
            let reply = match request {
                Request::Inspect(update) => {
                    last_inspection = Instant::now();
                    self.inspect(&panel, update, || {
                        authorize() && password::connected(client)
                    })?
                }
                Request::Present(g) if self.reviewing() => self.present(&panel, g)?,
                Request::Commit {
                    generation,
                    terminal,
                } if self.reviewing() => {
                    if !authorize() {
                        return Err(DENIED.into());
                    }
                    let committed = self.gate.commit(generation, self.elapsed());
                    if committed {
                        self.launch.generation = generation;
                        self.launch.terminal = terminal;
                        let terminal = session::deliver(self.user, &self.launch)?;
                        terminal.set_nonblocking(true)?;
                        self.delivered = Some(terminal);
                    }
                    Reply::Committed(committed)
                }
                Request::Focus => {
                    ui::focus(&panel);
                    Reply::Rendered
                }
                Request::Running if self.delivered.is_some() && !self.finished => {
                    self.password.take();
                    let (sent, rx) = mpsc::channel();
                    panel.update(move |s, tx| {
                        if !s.closed {
                            s.end_sudo_password();
                            s.scene = Scene::Running;
                            s.collapsed = true;
                            tx.after_presented(
                                move |_: &mut keyveil_overlay::OverlayState, outcome, _| {
                                    if outcome.is_presented() {
                                        let _ = sent.send(());
                                    }
                                },
                            );
                        }
                    });
                    rx.recv_timeout(Duration::from_secs(1))
                        .map_err(|_| DENIED)?;
                    Reply::Rendered
                }
                Request::Finished(view) if self.delivered.is_some() && !self.finished => {
                    self.finished = true;
                    self.password.take();
                    self.delivered.take();
                    panel.update(move |s, _| {
                        if !s.closed {
                            s.end_sudo_password();
                            view.display(s)
                        }
                    });
                    Reply::Rendered
                }
                _ => return Err(DENIED.into()),
            };
            if !valid() {
                return Err(DENIED.into());
            }
            wire::write(client, &reply)?;
        }
    }

    fn reviewing(&self) -> bool {
        self.delivered.is_none() && !self.finished
    }

    fn inspect(
        &mut self,
        panel: &ui::Panel,
        update: Option<keyveil_daemon::Status>,
        valid: impl Fn() -> bool,
    ) -> io::Result<Reply> {
        let (tx, rx) = mpsc::channel();
        panel.update_if(move |s, _| {
            let changed = update.is_some();
            if let Some(update) = update {
                status::apply(s, Some(update));
            }
            let cancelled =
                s.closed && matches!(s.take_answer(), Some(CredentialAnswer::Cancelled));
            let _ = tx.send((Snapshot::capture(s), s.has_answer(), cancelled));
            changed
        });
        let (mut snapshot, submitted, mut cancelled) =
            rx.recv_timeout(TIMEOUT).map_err(|_| DENIED)?;
        if !snapshot.closed
            && let (Some(terminal), Some(password)) = (&self.delivered, &mut self.password)
        {
            if submitted {
                cancelled = matches!(
                    password.submit(terminal, self.launch.terminal, panel, valid)?,
                    Response::Cancelled
                );
                snapshot.closed = cancelled;
            } else {
                password.poll(terminal, self.user, self.launch.terminal, panel)?;
            }
        }
        if snapshot.closed {
            self.finished = true;
            if self.password.as_ref().is_some_and(Password::pending)
                && let Some(terminal) = &mut self.delivered
            {
                if !cancelled {
                    return Err(DENIED.into());
                }
                session::cancel_prompt(terminal)?;
            }
            self.delivered.take();
            self.password.take();
        }
        let generation = snapshot.generation;
        let remaining = self
            .gate
            .observe(generation, snapshot.visible, self.elapsed());
        snapshot.ready = remaining == Some(0);
        if let Some(seconds) = remaining
            && self.launch.cache
            && seconds > 0
        {
            panel.update_if(move |s, _| {
                if !ui::command_visible(s)
                    || s.presentation_generation() != generation
                    || s.countdown == seconds
                {
                    return false;
                }
                s.countdown = seconds;
                true
            });
        }
        Ok(Reply::Snapshot(snapshot))
    }

    fn present(&mut self, panel: &ui::Panel, generation: u64) -> io::Result<Reply> {
        let (sent, rx) = mpsc::channel();
        panel.update(move |s, tx| {
            let mut gate = s.presentation_gate();
            tx.after_presented(move |s: &mut keyveil_overlay::OverlayState, outcome, _| {
                let permit = (s.presentation_generation() == generation
                    && gate.confirm_frame(s, outcome))
                .then(|| s.launch_permit());
                let _ = sent.send(permit);
            });
        });
        let permit = rx.recv_timeout(TIMEOUT).map_err(|_| DENIED)?;
        if let Some(permit) = permit {
            self.gate.present(generation, permit, self.elapsed())?;
            Ok(Reply::Presented(true))
        } else {
            Ok(Reply::Presented(false))
        }
    }
}
