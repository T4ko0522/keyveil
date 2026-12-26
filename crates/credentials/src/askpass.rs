use std::io::{self, Write};

use rune_edit::SecretString;

#[derive(Clone, Copy)]
pub enum Source {
    Git,
    Sudo,
    Ssh,
}

/// A dialog owned by this AskPass invocation.
pub trait Ui {
    fn input(&mut self, prompt: &str) -> Option<SecretString>;
    fn confirm(&mut self, prompt: &str) -> bool;
    fn notify(&mut self, prompt: &str);
    fn response_sent(&mut self) {}
}

#[derive(Debug)]
pub enum Error {
    Cancelled,
    UnsupportedMode,
    InvalidInput,
    Output(io::Error),
}

/// Writes a single response to the calling SSH process.
pub fn run(
    mode: Option<&str>,
    prompt: &str,
    ui: &mut impl Ui,
    output: &mut impl Write,
) -> Result<(), Error> {
    match mode {
        None => {
            let secret = ui.input(prompt).ok_or(Error::Cancelled)?;
            respond(secret, output)?;
            ui.response_sent();
            Ok(())
        }
        Some("confirm") => {
            if ui.confirm(prompt) {
                ui.response_sent();
                Ok(())
            } else {
                Err(Error::Cancelled)
            }
        }
        Some("none") => {
            ui.notify(prompt);
            Ok(())
        }
        Some(_) => Err(Error::UnsupportedMode),
    }
}

/// Write one AskPass response and immediately destroy its storage.
pub fn respond(secret: SecretString, output: &mut impl Write) -> Result<(), Error> {
    secret.expose_secret(|value| {
        if value.contains(['\n', '\r', '\0']) {
            return Err(Error::InvalidInput);
        }
        writeln!(output, "{value}").map_err(Error::Output)
    })?;
    // The writer no longer borrows the response. A flush may block.
    drop(secret);
    output.flush().map_err(Error::Output)
}

/// OpenSSH's user-presence notification. Other `none` hints remain informational.
pub fn touch_requested(prompt: &str) -> bool {
    let Some(rest) = prompt.strip_prefix("Confirm user presence for key ") else {
        return false;
    };
    let Some((kind, fingerprint)) = rest.split_once(' ') else {
        return false;
    };
    matches!(
        kind,
        "ED25519-SK"
            | "ECDSA-SK"
            | "ED25519-SK-CERT"
            | "ECDSA-SK-CERT"
            | "ECDSA384-SK"
            | "ECDSA384-SK-CERT"
    ) && fingerprint
        .lines()
        .next()
        .is_some_and(|line| !line.trim().is_empty())
}
