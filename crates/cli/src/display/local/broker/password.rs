//! Service AskPass on the committed display lease. The public presenter never
//! owns the response descriptor or sees the answer.
use keyveil_credentials::{
    askpass,
    managed::{DENIED, sudo},
};
use keyveil_daemon::streams;
use keyveil_overlay::{CredentialAnswer, ui};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    net::sockopt::socket_peercred,
};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    sync::mpsc,
    time::Duration,
};

const TIMEOUT: Duration = Duration::from_secs(1);

struct Prompt {
    helper: UnixStream,
    pipe: File,
}

pub(super) enum Response {
    Sent,
    Cancelled,
}

pub(super) struct Password {
    expected: sudo::Invocation,
    allow_input: bool,
    pid: [u8; 4],
    received: usize,
    listener: Option<UnixListener>,
    prompt: Option<Prompt>,
}

pub(super) fn connected(socket: &UnixStream) -> bool {
    let mut watch = [PollFd::new(socket, PollFlags::RDHUP)];
    matches!(poll(&mut watch, Some(&Timespec::default())), Ok(0))
}

impl Password {
    pub fn pending(&self) -> bool {
        self.prompt.is_some()
    }

    pub fn new(expected: sudo::Invocation, allow_input: bool) -> Self {
        Self {
            expected,
            allow_input,
            pid: [0; 4],
            received: 0,
            listener: None,
            prompt: None,
        }
    }

    // Only the directly connected terminal announces the child it spawned.
    // A fast command may already have exited before the first poll.
    pub fn poll(
        &mut self,
        mut terminal: &UnixStream,
        user: u32,
        service_pid: i32,
        panel: &ui::Panel,
    ) -> io::Result<()> {
        if self.received < self.pid.len() {
            match terminal.read(&mut self.pid[self.received..]) {
                Ok(n) => self.received += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e),
            }
            if self.received < self.pid.len() || !connected(terminal) {
                return Ok(());
            }
            let listener =
                UnixListener::bind_addr(&sudo::address(user, u32::from_be_bytes(self.pid))?)?;
            listener.set_nonblocking(true)?;
            self.listener = Some(listener);
        }
        if let Some(prompt) = &self.prompt {
            return if connected(&prompt.helper) && connected(terminal) {
                Ok(())
            } else {
                Err(DENIED.into())
            };
        }
        let Some(listener) = &self.listener else {
            return Ok(());
        };
        let (helper, _) = match listener.accept() {
            Ok(pair) => pair,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) => return Err(e),
        };
        if socket_peercred(&helper)?.uid.as_raw() != user {
            return Ok(());
        }
        helper.set_read_timeout(Some(TIMEOUT))?;
        helper.set_write_timeout(Some(TIMEOUT))?;
        let pipe = File::from(streams::receive_one(&helper)?);
        sudo::verify_local(
            &helper,
            &pipe,
            u32::from_be_bytes(self.pid),
            service_pid,
            &self.expected,
        )?;
        if !connected(&helper) || !connected(terminal) {
            return Err(DENIED.into());
        }
        if !self.allow_input {
            // Close the verified helper without acknowledging it. Keep the
            // display lease alive to report sudo's actual exit status.
            return Ok(());
        }
        self.prompt = Some(Prompt { helper, pipe });
        let (tx, rx) = mpsc::channel();
        panel.update(move |s, _| {
            let _ = tx.send(s.begin_sudo_password());
        });
        if !rx.recv_timeout(TIMEOUT).map_err(|_| DENIED)? {
            return Err(DENIED.into());
        }
        Ok(())
    }

    pub fn submit(
        &mut self,
        terminal: &UnixStream,
        service_pid: i32,
        panel: &ui::Panel,
        valid: impl Fn() -> bool,
    ) -> io::Result<Response> {
        let Prompt { helper, pipe } = self.prompt.as_mut().ok_or(DENIED)?;
        sudo::verify_local(
            helper,
            pipe,
            u32::from_be_bytes(self.pid),
            service_pid,
            &self.expected,
        )?;
        let (tx, rx) = mpsc::channel();
        panel.update(move |s, _| {
            let answer = match s.take_answer() {
                Some(CredentialAnswer::Cancelled) if s.closed => Some(CredentialAnswer::Cancelled),
                Some(answer) if !s.closed && !s.hidden && !s.collapsed => {
                    s.end_sudo_password();
                    Some(answer)
                }
                _ => None,
            };
            let _ = tx.send(answer);
        });
        let secret = match rx.recv_timeout(TIMEOUT).map_err(|_| DENIED)? {
            Some(CredentialAnswer::Secret(secret)) => secret,
            // Esc can supersede Enter during verification. Retain both FDs
            // until the terminal has acknowledged cancellation.
            Some(CredentialAnswer::Cancelled) => return Ok(Response::Cancelled),
            _ => return Err(DENIED.into()),
        };
        if !valid() || !connected(helper) || !connected(terminal) {
            return Err(DENIED.into());
        }
        askpass::respond(secret, pipe).map_err(|_| DENIED)?;
        helper.write_all(b"Y")?;
        self.prompt.take();
        Ok(Response::Sent)
    }
}
