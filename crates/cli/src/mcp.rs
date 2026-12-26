//! Opt-in local stdio transport. A fresh CLI process owns each UI request.
//! Its private control stream carries withdrawal and a bounded result, never approval.
mod wire;
pub(crate) use wire::withdrawn;
use wire::{Action, Outbox, Request, Session, error, reply};

use crate::session;
use keyveil_agent::Invocation;
use keyveil_core::{Config, Outcome};
use serde_json::{Value, json};
use std::{
    io::{self, Read},
    net::Shutdown,
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    process::{Child, Command, Stdio},
    sync::{Arc, mpsc},
    time::Duration,
};

const DENIED: io::ErrorKind = io::ErrorKind::PermissionDenied;
// Neither audit operation runs under the display lease's deadline.
pub(super) const AUDIT_LOCK_TIMEOUT: Duration = Duration::from_secs(5);

struct Worker {
    child: Child,
    control: UnixStream,
    id: Value,
    cancelled: bool,
}
impl Worker {
    fn start(id: Value, request: Request) -> io::Result<Self> {
        let inv = request.inv;
        if std::fs::canonicalize(&inv.cwd)?.as_os_str() != inv.cwd.as_os_str() {
            return Err(DENIED.into());
        }
        let (control, child_side) = UnixStream::pair()?;
        control.set_read_timeout(Some(Duration::from_secs(1)))?;
        let child = Command::new(std::env::current_exe()?)
            .args(["mcp-sudo", "--impact", &inv.impact, "--"])
            .arg(inv.executable)
            .args(inv.arguments)
            .current_dir(inv.cwd)
            .stdin(OwnedFd::from(child_side))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self {
            child,
            control,
            id,
            cancelled: false,
        })
    }
    fn cancel(&mut self) {
        self.cancelled = true;
        let _ = self.control.shutdown(Shutdown::Write);
    }
    fn finish(&self) -> Value {
        let mut input = Vec::new();
        let result = (&self.control)
            .take(1024)
            .read_to_end(&mut input)
            .ok()
            .and_then(|_| keyveil_agent::json::parse(&input))
            .unwrap_or_else(|| json!({"outcome":"unknown","exitCode":null}));
        let mut body = result;
        body["requestId"] = self.id.clone();
        reply(
            self.id.clone(),
            json!({"isError":body["outcome"]!="success",
            "content":[{"type":"text","text":body.to_string()}],"structuredContent":body}),
        )
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel();
        let _ = self.child.wait();
    }
}

pub fn serve(config: Config) -> io::Result<u8> {
    if !config.agent_sudo.mcp {
        return Err(DENIED.into());
    }
    let output = Outbox::new(std::fs::File::from(
        io::stdout().as_fd().try_clone_to_owned()?,
    ));
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut reader = io::stdin().lock();
        while let Ok(bytes) = keyveil_daemon::read_frame(&mut reader) {
            if tx.send(keyveil_agent::json::parse(&bytes)).is_err() {
                break;
            }
        }
    });
    let mut session = Session::default();
    let mut active: Option<Worker> = None;
    loop {
        if output.writer.is_finished() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if let Some(worker) = active.as_mut()
            && worker.child.try_wait()?.is_some()
        {
            if !worker.cancelled {
                output.send(worker.finish())?;
            }
            active = None;
        }
        let msg = match rx.recv_timeout(Duration::from_millis(25)) {
            Ok(Some(msg)) => msg,
            Ok(None) => {
                output.send(error(Value::Null, -32700))?;
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                drop(active);
                output.finish()?;
                return Ok(0);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
        };
        match session.dispatch(msg) {
            Action::Ignore => (),
            Action::Reply(value) => output.send(value)?,
            Action::Cancel(id) => {
                if let Some(worker) = active.as_mut()
                    && worker.id == id
                {
                    worker.cancel();
                }
            }
            Action::Start(id, request) => {
                if active.is_some() {
                    output.send(error(id, -32000))?;
                    continue;
                }
                match Worker::start(id.clone(), *request) {
                    Ok(worker) => active = Some(worker),
                    Err(_) => output.send(error(id, -32000))?,
                }
            }
        }
    }
}

pub fn worker(config: Config, args: &[String]) -> io::Result<u8> {
    if !config.agent_sudo.mcp {
        return Err(DENIED.into());
    }
    let control = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    control.set_nonblocking(true)?;
    let peer = session::peer_pid(&control)?;
    if Some(peer) != rustix::process::getppid().map(|pid| pid.as_raw_nonzero().get())
        || withdrawn(&control)
    {
        return Err(DENIED.into());
    }
    let inv = Invocation::parse(args, std::env::current_dir()?).map_err(|_| DENIED)?;
    let control = Arc::new(control);
    let result = crate::run_request(config, inv, None, Some(control.clone()))?;
    let (report, history_failed) = match result {
        crate::RequestResult::ReceiptFailed(_) => (
            crate::execution::Report::interrupted(keyveil_history::Reason::Unavailable, true),
            true,
        ),
        crate::RequestResult::Finished {
            report,
            history_failed,
        } => (report, history_failed),
    };
    let outcome = if report.stopped {
        report.result
    } else {
        Outcome::Unknown
    };
    let mut body = json!({"outcome":outcome,"exitCode":report.code});
    if history_failed {
        body["warning"] = "history-save-failed".into();
    }
    serde_json::to_writer(&*control, &body)?;
    Ok(report.status())
}
