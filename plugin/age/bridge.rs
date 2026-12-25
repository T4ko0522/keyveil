//! Compiled into age-plugin-yubikey. Dialog control never carries age protocol data.
use super::SecretString;
use std::{
    env,
    io::{self, Read, Write},
    process::{Child, Command, Stdio},
};
#[derive(Default)]
pub(super) struct Panel(Option<Session>);
impl Panel {
    pub(super) fn complete(mut self) {
        if let Some(mut session) = self.0.take() {
            session.completed = session
                .control
                .as_mut()
                .is_some_and(|pipe| pipe.write_all(b"S").is_ok());
        }
    }
    pub(super) fn clear(&mut self) {
        self.0 = None;
    }
}
pub(super) fn identity() -> bool {
    env::args_os()
        .nth(1)
        .is_some_and(|v| v == "--age-plugin=identity-v1")
}
struct Session {
    child: Child,
    control: Option<io::PipeWriter>,
    completed: bool,
}
fn launch(operation: &str) -> io::Result<Session> {
    let exe = env::current_exe()?;
    let prefix = exe
        .parent()
        .and_then(|p| p.parent())
        .ok_or(io::ErrorKind::NotFound)?;
    // Keep stdin available for age HUP detection. The helper reads only
    // this private control pipe on fd 2 and returns the PIN on stdout.
    let (reader, writer) = io::pipe()?;
    let child = Command::new(prefix.join("libexec/keyveil-plugin-age"))
        .arg(operation)
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(reader)
        .spawn()?;
    Ok(Session {
        child,
        control: Some(writer),
        completed: false,
    })
}
impl Drop for Session {
    fn drop(&mut self) {
        drop(self.control.take());
        if !self.completed {
            drop(self.child.stdout.take());
        }
        let _ = self.child.wait();
    }
}
pub(super) fn pin(panel: &mut Panel) -> Option<SecretString> {
    panel.clear();
    let mut child = launch("pin").ok()?;
    let mut size = [0];
    let reply = child.child.stdout.as_mut()?;
    reply.read_exact(&mut size).ok()?;
    if !(6..=8).contains(&size[0]) {
        return None;
    }
    let mut bytes = vec![0; size[0] as usize];
    let result = reply.read_exact(&mut bytes);
    let pin = match String::from_utf8(bytes) {
        Ok(value) => Some(SecretString::from(value)),
        Err(error) => {
            let mut bytes = error.into_bytes();
            bytes.fill(0);
            std::hint::black_box(&bytes);
            None
        }
    };
    result.ok()?;
    let pin = pin?;
    panel.0 = Some(child);
    Some(pin)
}
pub(super) fn touch(panel: &mut Panel, required: bool) -> Option<Panel> {
    let mut notice = std::mem::take(panel);
    if required {
        if notice.0.is_none() {
            notice.0 = Some(launch("touch").ok()?);
        }
        let session = notice.0.as_mut()?;
        session.control.as_mut()?.write_all(b"T").ok()?;
    }
    Some(notice)
}
