//! One Assuan connection. Only public prompt metadata survives a dialog.
pub use crate::attempts::{Attempts, Counter, Pin, Target};
use rune_edit::SecretString;
use std::io::{self, BufRead, Read, Write};

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prompt {
    pub description: String,
    pub label: String,
    pub ok: String,
    pub cancel: String,
    pub error: String,
    pub repeat: Option<String>,
    pub repeat_error: String,
    /// Display-only text from GnuPG. Only `attempts` can block input.
    pub pin_notice: Option<String>,
    pub attempts: Attempts,
}

impl Prompt {
    // Keep the full text for this dialog only. A later GETPIN may target another PIN.
    fn take_dialog(&mut self) -> Self {
        let current = self.clone();
        take_pin_notice(&mut self.description);
        self.error.clear();
        current
    }

    fn clear_repeat(&mut self) {
        self.repeat = None;
        self.repeat_error.clear();
    }
}

pub trait Ui {
    fn message(&mut self, prompt: Prompt) -> bool;
    fn confirm(&mut self, prompt: Prompt) -> bool;
    fn blocked(&mut self, prompt: Prompt);
    /// If repeat was requested, return only a locally matched pair.
    fn input(&mut self, prompt: Prompt) -> Option<SecretString>;
    fn response_sent(&mut self) {}
}

const CANCELED: &str = "ERR 83886179 canceled";
const UNKNOWN_COMMAND: &str = "ERR 83886355 unknown command";

/// Sample the current request and its independently observed counter once per GETPIN.
pub fn run<'a>(
    mut reader: impl BufRead,
    out: &mut impl Write,
    ui: &mut impl Ui,
    mut counter: impl FnMut() -> Option<(Target<'a>, Counter<'a>)>,
) -> io::Result<()> {
    let mut prompt = Prompt::default();
    writeln!(out, "OK ready")?;
    out.flush()?;
    loop {
        let mut line = String::new();
        if reader.by_ref().take(1000).read_line(&mut line)? == 0 {
            return Ok(());
        }
        let line = line.strip_suffix('\n').ok_or(io::ErrorKind::InvalidData)?;
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (cmd, arg) = line.split_once(' ').unwrap_or((line, ""));
        let mut status = "OK";
        let mut answered = false;
        match cmd {
            "OPTION"
                if matches!(arg, "no-grab" | "grab")
                    || [
                        "ttyname=",
                        "ttytype=",
                        "lc-ctype=",
                        "lc-messages=",
                        "display=",
                        "default-",
                        "owner=",
                    ]
                    .iter()
                    .any(|prefix| arg.starts_with(prefix)) => {}
            "OPTION" => status = "ERR 83886254 unknown option",
            "GETINFO" if arg == "pid" => writeln!(out, "D {}", std::process::id())?,
            "SETDESC" => prompt.description = decode(arg)?,
            "SETOK" => prompt.ok = decode(arg)?,
            "SETCANCEL" => prompt.cancel = decode(arg)?,
            "SETPROMPT" => prompt.label = decode(arg)?,
            "SETERROR" => prompt.error = decode(arg)?,
            "SETREPEAT" => prompt.repeat = Some(decode(arg)?),
            "SETREPEATERROR" => prompt.repeat_error = decode(arg)?,
            "RESET" => prompt = Prompt::default(),
            "MESSAGE" if arg.is_empty() => {
                if !ui.message(prompt.take_dialog()) {
                    prompt.clear_repeat();
                    status = CANCELED;
                }
            }
            "CONFIRM" if matches!(arg, "" | "--focus=ok" | "--focus=cancel") => {
                if !ui.confirm(prompt.take_dialog()) {
                    prompt.clear_repeat();
                    status = CANCELED;
                } else {
                    answered = true;
                }
            }
            "GETPIN" if arg.is_empty() => {
                let notice = take_pin_notice(&mut prompt.description);
                let mut current = prompt.clone();
                let repeated = current.repeat.is_some();
                prompt.clear_repeat();
                current.attempts = Attempts::resolve(counter());
                if current.attempts == Attempts::Unknown {
                    current.pin_notice = notice;
                }
                prompt.error.clear();
                if matches!(current.attempts, Attempts::Last | Attempts::Locked) {
                    ui.blocked(current);
                    status = CANCELED;
                } else if let Some(secret) = ui.input(current) {
                    if repeated {
                        writeln!(out, "S PIN_REPEATED")?;
                    }
                    send(out, secret)?;
                    answered = true;
                } else {
                    status = CANCELED;
                }
            }
            "BYE" => {
                writeln!(out, "OK")?;
                return out.flush();
            }
            _ => status = UNKNOWN_COMMAND,
        }
        writeln!(out, "{status}")?;
        out.flush()?;
        if answered {
            ui.response_sent();
        }
    }
}

// scdaemon appends a localized line to SETDESC. Move the original text
// out of the persistent description so a second GETPIN cannot repeat it.
fn take_pin_notice(description: &mut String) -> Option<String> {
    let text = description.trim_end_matches(['\r', '\n']);
    let (body, line) = text.rsplit_once('\n').unwrap_or(("", text));
    let count = line
        .strip_prefix("Remaining attempts: ")
        .or_else(|| line.strip_prefix("残された試行回数: "))?;
    if count.parse::<u8>().ok()?.to_string() != count {
        return None;
    }
    let notice = line.to_owned();
    description.truncate(body.trim_end_matches(['\r', '\n']).len());
    Some(notice)
}

fn decode(value: &str) -> io::Result<String> {
    let mut decoded = Vec::new();
    let mut bytes = value.bytes();
    while let Some(b) = bytes.next() {
        decoded.push(if b == b'%' {
            let mut hex = || {
                bytes
                    .next()
                    .and_then(|c| char::from(c).to_digit(16))
                    .ok_or(io::ErrorKind::InvalidData)
            };
            (hex()? * 16 + hex()?) as u8
        } else {
            b
        });
    }
    String::from_utf8(decoded).map_err(|_| io::ErrorKind::InvalidData.into())
}

fn send(out: &mut impl Write, secret: SecretString) -> io::Result<()> {
    secret.expose_secret(|value| {
        out.write_all(b"D ")?;
        let mut len = 0;
        for byte in value.as_bytes() {
            let part: &[u8] = match byte {
                b'%' => b"%25",
                b'\r' => b"%0D",
                b'\n' => b"%0A",
                _ => std::slice::from_ref(byte),
            };
            if len + part.len() > 996 {
                out.write_all(b"\nD ")?;
                len = 0;
            }
            out.write_all(part)?;
            len += part.len();
        }
        out.write_all(b"\n")
    })
}
