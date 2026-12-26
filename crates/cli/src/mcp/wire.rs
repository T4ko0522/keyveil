//! Message validation and nonblocking interaction with the control loop.
use keyveil_agent::Invocation;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    io::{self, Write},
    os::unix::net::UnixStream,
    sync::mpsc,
    time::Duration,
};
#[cfg(test)]
#[path = "tests.rs"]
mod tests;

const VERSION: &str = "2025-06-18";
pub(crate) struct Request {
    pub(crate) inv: Invocation,
}
impl Request {
    fn parse(params: &Value) -> Option<Self> {
        if params["name"] != "sudo"
            || params
                .as_object()?
                .keys()
                .any(|k| !matches!(k.as_str(), "name" | "arguments" | "_meta"))
        {
            return None;
        }
        let args = params.get("arguments")?;
        if args.as_object()?.len() != 4 {
            return None;
        }
        let cwd = args["cwd"].as_str()?;
        let mut argv = vec![
            "--impact".into(),
            args["impact"].as_str()?.to_owned(),
            "--".into(),
            args["executable"].as_str()?.to_owned(),
        ];
        for arg in args["arguments"].as_array()? {
            argv.push(arg.as_str()?.to_owned());
        }
        let inv = Invocation::parse(&argv, cwd.into()).ok()?;
        Some(Self { inv })
    }
}

fn tool() -> Value {
    json!({"name":"sudo","description":"Request local Keyveil AI Sudo. Do not include secrets.",
    "inputSchema":{"type":"object","additionalProperties":false,
        "required":["impact","executable","arguments","cwd"],"properties":{
            "impact":{"type":"string","minLength":1},"executable":{"type":"string","pattern":"^/"},
            "arguments":{"type":"array","items":{"type":"string"}},"cwd":{"type":"string","pattern":"^/"}
        }}})
}
pub(crate) fn reply(id: Value, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}
pub(crate) fn error(id: Value, code: i32) -> Value {
    let message = match code {
        -32700 => "Parse error",
        -32601 => "Method not found",
        -32602 => "Invalid params",
        -32000 => "Request unavailable",
        _ => "Invalid request",
    };
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
#[derive(Default)]
pub(crate) struct Session {
    negotiated: bool,
    ready: bool,
    ids: HashSet<String>,
}
pub(crate) enum Action {
    Reply(Value),
    Start(Value, Box<Request>),
    Cancel(Value),
    Ignore,
}
impl Session {
    pub(crate) fn dispatch(&mut self, msg: Value) -> Action {
        let invalid = || Action::Reply(error(Value::Null, -32600));
        if msg["jsonrpc"] != "2.0" || msg.get("result").is_some() || msg.get("error").is_some() {
            return invalid();
        }
        let Some(method) = msg["method"].as_str() else {
            return invalid();
        };
        let params = &msg["params"];
        let Some(id) = msg.get("id").cloned() else {
            return match method {
                "notifications/initialized" if self.negotiated => {
                    self.ready = true;
                    Action::Ignore
                }
                "notifications/cancelled" if self.ready => {
                    Action::Cancel(params["requestId"].clone())
                }
                _ => Action::Ignore,
            };
        };
        if !(id.is_i64() || id.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 128))
            || self.ids.len() >= 4096
            || !self.ids.insert(id.to_string())
        {
            return invalid();
        }
        match method {
            "initialize"
                if !self.negotiated
                    && params["protocolVersion"].is_string()
                    && params["capabilities"].is_object()
                    && params["clientInfo"].is_object() =>
            {
                self.negotiated = true;
                Action::Reply(reply(
                    id,
                    json!({"protocolVersion":VERSION,"capabilities":{"tools":{}},
                    "serverInfo":{"name":"keyveil","version":env!("CARGO_PKG_VERSION")}}),
                ))
            }
            "ping" => Action::Reply(reply(id, json!({}))),
            _ if !self.ready => Action::Reply(error(id, -32600)),
            "tools/list" => Action::Reply(reply(id, json!({"tools":[tool()]}))),
            "tools/call" => match Request::parse(params) {
                Some(req) => Action::Start(id, Box::new(req)),
                None => Action::Reply(error(id, -32602)),
            },
            _ => Action::Reply(error(id, -32601)),
        }
    }
}

pub(crate) fn withdrawn(control: &UnixStream) -> bool {
    use rustix::net::{RecvFlags, recv};
    let mut byte = [0];
    !matches!(
        recv(control, &mut byte, RecvFlags::PEEK | RecvFlags::DONTWAIT),
        Err(rustix::io::Errno::AGAIN)
    )
}

// Never let a stalled stdout keep the control loop from reading a cancellation.
// A full queue or failed writer terminates the session, dropping the worker.
pub(crate) struct Outbox {
    tx: mpsc::SyncSender<Value>,
    pub(crate) writer: std::thread::JoinHandle<io::Result<()>>,
    done: mpsc::Receiver<()>,
}
impl Outbox {
    pub(crate) fn new(mut writer: impl Write + Send + 'static) -> Self {
        let (tx, rx) = mpsc::sync_channel(8);
        let (finished, done) = mpsc::sync_channel(1);
        let writer = std::thread::spawn(move || {
            let result = (|| {
                for value in rx {
                    serde_json::to_writer(&mut writer, &value)?;
                    writer.write_all(b"\n")?;
                    writer.flush()?;
                }
                Ok(())
            })();
            let _ = finished.send(());
            result
        });
        Self { tx, writer, done }
    }
    pub(crate) fn send(&self, value: Value) -> io::Result<()> {
        self.tx
            .try_send(value)
            .map_err(|_| io::ErrorKind::BrokenPipe.into())
    }
    pub(crate) fn finish(self) -> io::Result<()> {
        drop(self.tx);
        // EOF drains already accepted replies, but a stalled reader must not
        // prevent session termination after withdrawal of the active request.
        self.done
            .recv_timeout(Duration::from_secs(1))
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => io::ErrorKind::TimedOut,
                mpsc::RecvTimeoutError::Disconnected => io::ErrorKind::BrokenPipe,
            })?;
        self.writer.join().map_err(|_| io::ErrorKind::BrokenPipe)?
    }
}
