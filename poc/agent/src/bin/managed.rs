//! Offline broker probes. No operation is enabled outside this guest.
#[path = "managed/origin.rs"]
mod origin;
#[path = "microvm/samples.rs"]
mod samples;
#[allow(dead_code)]
#[path = "microvm/session.rs"]
mod session;

use std::{env, process::ExitCode};

fn main() -> ExitCode {
    let Some(uid) = session::guest_uid() else {
        return ExitCode::FAILURE;
    };
    match (uid.as_str(), env::args().nth(1).as_deref()) {
        ("1100", Some("private")) => origin::private(),
        ("1302", Some("origin")) => origin::test(),
        ("1302", _) => origin::pinentry(),
        _ => return ExitCode::FAILURE,
    }
    ExitCode::SUCCESS
}
