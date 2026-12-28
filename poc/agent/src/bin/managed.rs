//! Offline broker probes. No operation is enabled outside this guest.
#[path = "managed/distribution.rs"]
mod distribution;
#[path = "managed/git.rs"]
mod git;
#[path = "microvm/secrets/input.rs"]
mod input;
#[path = "managed/openpgp.rs"]
mod openpgp;
#[path = "managed/origin.rs"]
mod origin;
#[path = "microvm/samples.rs"]
mod samples;
#[allow(dead_code)]
#[path = "microvm/session.rs"]
mod session;
#[path = "managed/ssh.rs"]
mod ssh;
#[path = "managed/sudo.rs"]
mod sudo;

#[path = "microvm/status.rs"]
mod snapshot;
use session::{SW, wait_for};
use snapshot::status;
use std::{env, process::ExitCode};

fn main() -> ExitCode {
    let Some(uid) = session::guest_uid() else {
        return ExitCode::FAILURE;
    };
    match (uid.as_str(), env::args().nth(1).as_deref()) {
        ("1100", Some("private")) => origin::private(),
        ("1100", Some("managed")) => {
            let session = session::Session::start("[touch]\nopenpgp_detector=true\n");
            let result = session
                .command(&env::current_exe().unwrap())
                .arg(env::args().nth(2).unwrap())
                .status()
                .unwrap();
            assert!(result.success());
            println!("MANAGED_OK");
        }
        ("1305", Some("seed-git")) => git::seed(),
        ("1100", Some("git")) => git::test(),
        ("1303", Some("seed-ssh")) => ssh::seed(),
        ("1100", Some("ssh")) => ssh::test(),
        ("1100", Some("ssh-payload")) => println!("SSH_AUTHENTICATED"),
        ("0", Some("distribution")) => distribution::test(),
        ("0", Some("pam")) => return sudo::pam(),
        ("0", Some("sudo-payload")) => sudo::payload(),
        ("1100", Some("sudo")) => sudo::test(),
        ("1100", Some("openpgp")) => openpgp::test(),
        ("1302", Some("seed")) => origin::seed(),
        ("1302", Some("origin")) => origin::test(),
        ("1302", _) => origin::pinentry(),
        _ => return ExitCode::FAILURE,
    }
    ExitCode::SUCCESS
}
