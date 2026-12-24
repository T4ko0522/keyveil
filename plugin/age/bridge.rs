//! Compiled into age-plugin-yubikey. Only its identity protocol gets dialogs.
use super::SecretString;
use std::{
    env,
    io::{self, Read},
    process::{Child, Command, Stdio},
};

pub(super) fn identity() -> bool {
    env::args_os()
        .nth(1)
        .is_some_and(|mode| mode == "--age-plugin=identity-v1")
}

fn launch(operation: &str) -> io::Result<Child> {
    let executable = env::current_exe()?;
    let prefix = executable
        .parent()
        .and_then(|dir| dir.parent())
        .ok_or(io::ErrorKind::NotFound)?;
    // The helper polls stdin for client hangup but never reads it. Its stdout
    // is a private pipe, never the plugin protocol stream.
    Command::new(prefix.join("libexec/keyveil-plugin-age"))
        .arg(operation)
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
}

pub(super) fn pin() -> Option<SecretString> {
    let mut child = launch("pin").ok()?;
    // The ninth byte detects oversized responses. Transfer ownership before
    // checking the exit code so a failed helper's partial response is wiped.
    let mut value = String::with_capacity(9);
    let size = child.stdout.take()?.take(9).read_to_string(&mut value);
    let pin = SecretString::from(value);
    (child.wait().ok()?.success() && matches!(size, Ok(6..=8))).then_some(pin)
}

pub(super) struct Touch(Child);

pub(super) fn touch() -> Option<Touch> {
    launch("touch").ok().map(Touch)
}

impl Drop for Touch {
    // End the notice when the PIV operation returns, including failures.
    fn drop(&mut self) {
        drop(self.0.stdout.take());
        let _ = self.0.wait();
    }
}
