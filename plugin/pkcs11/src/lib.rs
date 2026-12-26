//! PIN requests shared by the Rust helpers.
pub mod piv;

use keyveil_credentials::{
    display::RuneUi,
    pinentry::{Attempts, Prompt},
};
use rune_edit::SecretString;
use std::{
    ffi::c_ulong,
    io::{self, Write},
    ops::RangeInclusive,
};

pub struct PinRequest {
    source: &'static str,
    prompt: Prompt,
    bytes: RangeInclusive<usize>,
}

impl PinRequest {
    pub fn pkcs11(module: &str, context: bool, flags: c_ulong, min: usize, max: usize) -> Self {
        // CKF_USER_PIN_COUNT_LOW has no numerical meaning across tokens.
        const LOW: c_ulong = 0x10000;
        const FINAL_TRY: c_ulong = 0x20000;
        const LOCKED: c_ulong = 0x40000;
        let ja = keyveil_core::japanese();
        let attempts = if flags & LOCKED != 0 {
            Attempts::Locked
        } else if flags & FINAL_TRY != 0 {
            Attempts::Last
        } else {
            Attempts::Unknown
        };
        let label = match (context, ja) {
            (true, true) => "鍵の操作用 PIN",
            (true, false) => "Key operation PIN",
            (false, true) => "ユーザー PIN",
            (false, false) => "User PIN",
        };
        let low = flags & LOW != 0 && attempts == Attempts::Unknown;
        Self {
            source: "pkcs11-tool",
            prompt: Prompt {
                description: format!("{label}\n{module}"),
                attempts,
                pin_notice: low.then(|| {
                    if ja {
                        "PIN の残り試行回数が少なくなっています".into()
                    } else {
                        "Few PIN attempts left".into()
                    }
                }),
                ..Prompt::default()
            },
            bytes: min.max(1)..=max.min(1024),
        }
    }

    /// Recheck the caller when the display lease ends, before releasing the PIN.
    pub fn run(self, output: impl Write, ended: impl Fn() -> bool + Sync) -> io::Result<()> {
        if ended() {
            return Err(io::ErrorKind::NotConnected.into());
        }
        let ui = RuneUi::load()?;
        let result = self.respond(output, |source, prompt| {
            ui.agent_pin(source, prompt, &ended).filter(|_| !ended())
        });
        if result.is_ok() && !ended() {
            ui.response_sent();
        }
        result
    }

    fn respond(
        self,
        mut output: impl Write,
        dialog: impl FnOnce(&str, Prompt) -> Option<SecretString>,
    ) -> io::Result<()> {
        let blocked = matches!(self.prompt.attempts, Attempts::Last | Attempts::Locked);
        let secret = dialog(self.source, self.prompt).ok_or(io::ErrorKind::Interrupted)?;
        secret.expose_secret(|pin| {
            if blocked || !self.bytes.contains(&pin.len()) || pin.chars().any(char::is_control) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            output.write_all(pin.as_bytes())
        })?;
        drop(secret);
        output.flush()
    }
}

#[cfg(test)]
#[path = "../../../crates/credentials/tests/support/pin_response.rs"]
mod pin_response;

#[cfg(test)]
mod tests;
