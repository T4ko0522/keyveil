//! Product SSH fixture, runnable only in the disposable guest.
#[path = "../../vm/product.rs"]
mod product;
#[path = "microvm/session.rs"]
mod session;
#[path = "../../../virtual_pointer.rs"]
mod virtual_pointer;

use serde_json::Value;
use session::{LIMIT, OBSERVE, Process, SW, Session, guest_uid, wait_for};
use std::{
    env, fs,
    path::Path,
    process::{Command, ExitCode, Stdio},
    thread,
    time::{Duration, Instant},
};

fn main() -> ExitCode {
    let Some(uid) = guest_uid() else {
        return ExitCode::FAILURE;
    };
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [mode] if mode == "local-product" && uid == "1100" => {
            let session =
                Session::start("[overlay]\noutput='HEADLESS-1'\nhide_on_fullscreen=false\n");
            let (_connection, _pointer) = virtual_pointer::pointer(&session.display);
            if session
                .command(&env::current_exe().unwrap())
                .arg("product")
                .status()
                .unwrap()
                .success()
            {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        [mode] if mode == "product" && uid == "1100" => {
            product::run();
            ExitCode::SUCCESS
        }
        [mode] if mode == "pam" && uid == "0" => product::authenticate(),
        [mode, case, rest @ ..] if mode == "product-payload" && uid == "0" => {
            product::payload(case, rest)
        }
        _ => ExitCode::FAILURE,
    }
}
