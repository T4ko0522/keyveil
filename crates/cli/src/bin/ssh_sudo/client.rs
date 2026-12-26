//! Each request gets a fresh, strictly verified SSH transport and a local lease.
use super::{
    request::{INVALID, Request},
    wire,
};
use keyveil_core::{Config, japanese};
use keyveil_daemon::{Client, Command, Event, Kind};
use keyveil_history::{History, Observation, Reason, Record};
use keyveil_overlay::{CredentialAnswer, OverlayState, Scene, ui};
use std::{
    io::{self, Write},
    process::{Child, Command as Process, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const TICK: Duration = Duration::from_millis(35);
const TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultCode {
    Denied,
    Unknown,
    Exited(u8),
}

impl ResultCode {
    fn observation(self, elapsed_ms: u64) -> Observation {
        use keyveil_core::Outcome;
        let (result, exit_code, reason) = match self {
            Self::Denied => (Outcome::Cancelled, None, Some(Reason::Rejected)),
            Self::Unknown => (Outcome::Unknown, None, Some(Reason::Unverified)),
            Self::Exited(code) => (
                if code == 0 {
                    Outcome::Success
                } else {
                    Outcome::Failed
                },
                Some(i32::from(code)),
                None,
            ),
        };
        Observation::Finished {
            result,
            elapsed_ms,
            exit_code,
            reason,
        }
    }
}

fn ssh(r: &Request) -> Process {
    let mut cmd = Process::new(option_env!("KEYVEIL_SSH_PROGRAM").unwrap_or("/usr/bin/ssh"));
    cmd.args([
        "-F",
        "/dev/null",
        "-T",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "ControlPath=none",
        "-o",
        "ControlMaster=no",
        "-o",
        "BatchMode=yes",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "ForwardAgent=no",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ServerAliveInterval=5",
        "-o",
        "ServerAliveCountMax=2",
        "-p",
        &r.port.to_string(),
        "-l",
        &r.login,
        "--",
        &r.host,
        "keyveil-ssh-sudo --serve",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped());
    cmd
}

fn challenge(r: &Request, line: &str) -> io::Result<(String, bool)> {
    let mut parts = line.strip_prefix("ready ").ok_or(INVALID)?.splitn(3, ' ');
    let id = parts.next().ok_or(INVALID)?;
    let policy = parts.next().ok_or(INVALID)?;
    let echo = parts.next().ok_or(INVALID)?;
    let cache = match policy {
        "cache" => true,
        "fresh" => false,
        _ => return Err(INVALID.into()),
    };
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        || echo != r.encode()?
    {
        return Err(INVALID.into());
    }
    Ok((format!("{id} {policy}"), cache))
}

struct Connection {
    child: Child,
    id: String,
    cache: bool,
    sent: bool,
}

impl Connection {
    fn connect(request: &Request) -> io::Result<Self> {
        let mut link = Self {
            child: ssh(request).spawn()?,
            id: String::new(),
            cache: false,
            sent: false,
        };
        link.write(&request.encode()?)?;
        let reply = wire::receive(link.output()?, Instant::now() + Duration::from_secs(20))?;
        (link.id, link.cache) = challenge(request, &reply)?;
        Ok(link)
    }
    fn write(&mut self, text: &str) -> io::Result<()> {
        let tx = self.child.stdin.as_mut().ok_or(INVALID)?;
        writeln!(tx, "{text}")?;
        tx.flush()
    }
    fn output(&self) -> io::Result<&std::process::ChildStdout> {
        self.child.stdout.as_ref().ok_or_else(|| INVALID.into())
    }
    fn ready(&self) -> io::Result<bool> {
        wire::pending(self.output()?, Duration::ZERO)
    }
    fn result(&mut self) -> io::Result<ResultCode> {
        let reply = wire::receive(self.output()?, Instant::now() + Duration::from_millis(350))?;
        let code = reply
            .strip_prefix(&format!("exit {} ", self.id))
            .and_then(|s| s.parse::<u8>().ok())
            .ok_or(INVALID)?;
        // The remote helper exits successfully after delivering one complete result.
        // A lost channel, an extra message or an abnormal helper exit is inconclusive.
        self.child.stdin.take();
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            if let Some(status) = self.child.try_wait()? {
                let mut byte = [0];
                if status.success()
                    && self.ready()?
                    && rustix::io::read(self.output()?, &mut byte)? == 0
                {
                    return Ok(ResultCode::Exited(code));
                }
                break;
            }
            thread::sleep(TICK);
        }
        Ok(ResultCode::Unknown)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // EOF is also a cancellation. Do not reconnect, even if the outcome is lost.
        if self.sent && self.child.stdin.is_some() {
            let _ = self.write("cancel");
        }
        self.child.stdin.take();
        let until = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < until {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            thread::sleep(TICK);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

type Snapshot = (bool, bool, u64, Option<keyveil_overlay::LaunchPermit>);

trait MonitorUi {
    fn snapshot(
        &self,
        reply: mpsc::Sender<Snapshot>,
        presented: mpsc::Sender<u64>,
        shown: Option<u64>,
    );
    fn focus(&self);
    fn running(&self);
}

impl MonitorUi for ui::Panel {
    fn snapshot(
        &self,
        reply: mpsc::Sender<Snapshot>,
        presented: mpsc::Sender<u64>,
        shown: Option<u64>,
    ) {
        self.update_if(move |s, context| {
            let generation = s.presentation_generation();
            let observe = shown != Some(generation) && ui::input_ready(s);
            if observe {
                // Retry discarded frames. A transparent entrance frame or a
                // previous expansion cannot attest to the current prompt.
                context.after_presented(move |s: &mut OverlayState, outcome, _| {
                    if s.presentation_generation() == generation
                        && ui::input_ready(s)
                        && matches!(outcome, ui::PresentedOutcome::Presented(Some(_)))
                    {
                        let _ = presented.send(generation);
                    }
                });
            }
            let confirmed = matches!(s.take_answer(), Some(CredentialAnswer::Confirmed));
            let _ = reply.send((
                s.closed,
                s.held(),
                generation,
                confirmed.then(|| s.launch_permit()),
            ));
            observe
        });
    }

    fn focus(&self) {
        ui::focus(self);
    }

    fn running(&self) {
        self.update(|s, _| {
            s.heading = Some(
                if s.japanese {
                    "SSH · 実行中"
                } else {
                    "SSH · Running"
                }
                .into(),
            )
        });
    }
}

fn poll(client: &mut Client, id: &str, panel: &impl MonitorUi) -> io::Result<()> {
    match client.send(&Command::Poll)? {
        Event::Granted { id: own } if own == id => Ok(()),
        Event::Focus { id: own } if own == id => {
            panel.focus();
            Ok(())
        }
        _ => Err(io::ErrorKind::PermissionDenied.into()),
    }
}

fn commit_approval(
    shown: Option<u64>,
    generation: u64,
    held: bool,
    permit: &keyveil_overlay::LaunchPermit,
) -> bool {
    !held && shown == Some(generation) && permit.commit()
}

fn monitor(
    panel: &impl MonitorUi,
    client: &mut Client,
    id: &str,
    link: &mut Connection,
    request: &Request,
    end: Instant,
    shutdown: mpsc::Receiver<()>,
) -> io::Result<ResultCode> {
    let (tx, frames) = mpsc::channel();
    let mut shown = None;
    let mut pending_snapshot = None;
    while Instant::now() < end && matches!(shutdown.try_recv(), Err(mpsc::TryRecvError::Empty)) {
        if link.ready()? {
            return if link.sent {
                link.result()
            } else {
                Ok(ResultCode::Denied)
            };
        }
        poll(client, id, panel)?;
        // Keep one UI request in flight while servicing the lease and SSH result.
        let reply = pending_snapshot.get_or_insert_with(|| {
            let (reply, rx) = mpsc::channel();
            panel.snapshot(reply, tx.clone(), shown);
            rx
        });
        let (closed, held, generation, permit) = match reply.recv_timeout(TICK) {
            Ok(snapshot) => {
                pending_snapshot = None;
                snapshot
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if closed {
            break;
        }
        if !link.sent {
            for epoch in frames.try_iter() {
                shown = Some(epoch);
            }
            if let Some(permit) = permit {
                let approve = request.approve(&link.id)?;
                poll(client, id, panel)?;
                if link.ready()?
                    || Instant::now() >= end
                    || !matches!(shutdown.try_recv(), Err(mpsc::TryRecvError::Empty))
                    || !commit_approval(shown, generation, held, &permit)
                {
                    break;
                }
                link.sent = true;
                link.write(&approve)?;
                panel.running();
            }
        }
        thread::sleep(TICK);
    }
    Ok(if link.sent {
        ResultCode::Unknown
    } else {
        ResultCode::Denied
    })
}
#[cfg(test)]
#[path = "client/monitoring_tests.rs"]
mod monitoring_tests;

pub fn run(request: Request) -> io::Result<ResultCode> {
    let mut config = Config::load()?;
    let socket = keyveil_daemon::socket_path()?;
    let link = Connection::connect(&request)?;
    let started = Instant::now();
    let id = keyveil_daemon::new_request_id()?;
    let history = History::new(
        keyveil_core::xdg_dir("XDG_STATE_HOME", ".local/state")?,
        std::mem::take(&mut config.audit),
    );
    let timestamp = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    };
    let mut row = Record::received(
        &id,
        timestamp(),
        &request.inv,
        keyveil_agent::identify_current(&request.inv),
        link.cache,
    );
    row.kind = "ssh-sudo".into();
    history.record(row.clone())?;
    let result = Client::connect(&socket)
        .and_then(|client| show(request, config, link, client, id, started + TIMEOUT));
    row.timestamp = timestamp();
    row.event = result
        .as_ref()
        .copied()
        .unwrap_or(ResultCode::Denied)
        .observation(started.elapsed().as_millis() as u64);
    if history.record(row).is_err() {
        eprintln!(
            "SSH · {}",
            if japanese() {
                "履歴の保存に失敗しました"
            } else {
                "Could not save history"
            }
        );
    }
    result
}

fn show(
    request: Request,
    config: Config,
    mut link: Connection,
    mut client: Client,
    id: String,
    end: Instant,
) -> io::Result<ResultCode> {
    let deadline_ms = (SystemTime::now() + TIMEOUT)
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_millis() as u64;
    let mut cmd = Command::Request {
        id: id.clone(),
        kind: Kind::SshSudo,
        deadline_ms,
    };
    loop {
        if Instant::now() >= end || link.ready()? {
            return Ok(ResultCode::Denied);
        }
        match client.send(&cmd)? {
            Event::Granted { id: own } if own == id => break,
            Event::Queued => {
                thread::sleep(TICK);
                cmd = Command::Poll;
            }
            _ => return Ok(ResultCode::Denied),
        }
    }
    let mut state = OverlayState::new(Scene::Confirm);
    state.japanese = japanese();
    state.theme = config.theme;
    state.await_delivery = true;
    state.heading = Some("SSH · AI Sudo".into());
    state.details = request.description(state.japanese);
    let (done, rx) = mpsc::channel();
    let (shutdown, disconnected) = mpsc::channel();
    let result = ui::launch(state, config.overlay, move |panel, app| {
        thread::spawn(move || {
            let result = monitor(
                &panel,
                &mut client,
                &id,
                &mut link,
                &request,
                end,
                disconnected,
            )
            .unwrap_or(if link.sent {
                ResultCode::Unknown
            } else {
                ResultCode::Denied
            });
            panel.close();
            app.quit();
            let _ = client.send(&Command::Release { id });
            drop(link);
            let _ = done.send(result);
        });
    });
    drop(shutdown);
    match rx.recv() {
        Ok(result) => Ok(result),
        Err(_) if result.is_err() => Err(io::ErrorKind::NotConnected.into()),
        Err(_) => Ok(ResultCode::Unknown),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn request() -> Request {
        Request::parse(
            &[
                "--login",
                "alice",
                "--host",
                "dev.example",
                "--cwd",
                "/",
                "--impact",
                "inspect",
                "--",
                "/bin/echo",
                "$(false)",
                "",
            ]
            .map(String::from),
        )
        .unwrap()
    }

    #[test]
    fn approval_requires_the_current_visible_frame_and_a_live_permit() {
        let mut state = OverlayState::new(Scene::Confirm);
        let epoch = state.presentation_generation();
        let permit = state.launch_permit();
        assert!(!commit_approval(None, epoch, false, &permit));
        assert!(!commit_approval(
            Some(epoch),
            epoch.wrapping_add(1),
            false,
            &permit
        ));
        assert!(!commit_approval(Some(epoch), epoch, true, &permit));
        state.event(keyveil_overlay::Event::Close);
        assert!(!commit_approval(Some(epoch), epoch, false, &permit));
        let mut state = OverlayState::new(Scene::Confirm);
        let permit = state.launch_permit();
        assert!(commit_approval(Some(epoch), epoch, false, &permit));
        assert!(!commit_approval(Some(epoch), epoch, false, &permit));
    }

    #[test]
    fn audit_distinguishes_lost_results_and_never_implies_authentication() {
        use keyveil_core::Outcome;
        use keyveil_history::{Observation, Reason};
        for (result, outcome, code, reason) in [
            (
                ResultCode::Denied,
                Outcome::Cancelled,
                None,
                Some(Reason::Rejected),
            ),
            (
                ResultCode::Unknown,
                Outcome::Unknown,
                None,
                Some(Reason::Unverified),
            ),
            (ResultCode::Exited(0), Outcome::Success, Some(0), None),
            (ResultCode::Exited(1), Outcome::Failed, Some(1), None),
        ] {
            assert_eq!(
                result.observation(17),
                Observation::Finished {
                    result: outcome,
                    elapsed_ms: 17,
                    exit_code: code,
                    reason
                }
            );
        }
    }

    #[test]
    fn only_a_fixed_helper_command_reaches_the_login_shell() {
        let cmd = ssh(&request());
        let args = cmd
            .get_args()
            .map(|s| s.to_str().unwrap())
            .collect::<Vec<_>>();
        assert!(args.contains(&"StrictHostKeyChecking=yes"));
        assert!(args.contains(&"ControlPath=none"));
        assert_eq!(
            &args[args.len() - 2..],
            ["dev.example", "keyveil-ssh-sudo --serve"]
        );
        assert!(!args.contains(&"$(false)"));
    }
    #[test]
    fn mismatched_challenges_are_never_presented() {
        let request = request();
        let id = "12345678-1234-4321-baaa-123456789012";
        let reply = format!("ready {id} fresh {}", request.encode().unwrap());
        assert_eq!(
            challenge(&request, &reply).unwrap(),
            (format!("{id} fresh"), false)
        );
        assert!(challenge(&request, &reply.replace("fresh", "invalid")).is_err());
        assert!(challenge(&request, &reply.replace("alice", "bob")).is_err());
        assert!(challenge(&request, &reply.replace(id, "bad")).is_err());
    }
}
