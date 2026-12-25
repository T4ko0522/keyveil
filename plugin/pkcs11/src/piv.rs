//! YubiKey PIV dialogs. Each client supplies its own verified reply channel.
use crate::PinRequest;
use keyveil_credentials::{
    display::RuneUi,
    pinentry::{Attempts, Prompt},
};
use std::{io, os::unix::net::UnixStream};

pub fn pin_prompt() -> Prompt {
    Prompt {
        description: if keyveil_core::japanese() {
            "YubiKey の PIV PIN（6〜8 バイト）"
        } else {
            "YubiKey PIV PIN (6–8 bytes)"
        }
        .into(),
        ..Prompt::default()
    }
}

/// Only a count reported for this request can restrict input.
pub fn pin(source: &'static str, remaining: Option<u8>) -> PinRequest {
    let attempts = match remaining {
        Some(0) => Attempts::Locked,
        Some(1) => Attempts::Last,
        Some(2) => Attempts::Warning,
        Some(n) => Attempts::Remaining(n),
        None => Attempts::Unknown,
    };
    PinRequest {
        source,
        prompt: Prompt {
            attempts,
            ..pin_prompt()
        },
        bytes: 6..=8,
    }
}

/// The client decides when a touch is required and when the operation ends.
pub fn touch(source: &str, stream: UnixStream) -> io::Result<()> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    if !matches!(
        poll(
            &mut [PollFd::new(&stream, PollFlags::empty())],
            Some(&Timespec::default())
        ),
        Ok(0)
    ) {
        return Err(io::ErrorKind::NotConnected.into());
    }
    stream.set_nonblocking(true)?;
    RuneUi::load()?.card_touch(source, stream);
    Ok(())
}
