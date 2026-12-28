//! Private Git credential helper. An AskPass prompt on the desktop does not
//! identify a destination. Require the transport's structured request instead.
mod caller;
use keyveil_credentials::{
    askpass,
    managed::{
        DENIED, Role,
        dialog::{self, Answer, Dialog},
        git,
    },
    memory,
};
use std::{
    env,
    io::{self, Read, Write},
    process::ExitCode,
};
use zeroize::Zeroizing;

fn run() -> io::Result<()> {
    memory::protect()?;
    Role::Git.require_owner()?;
    let mut args = env::args_os().skip(1);
    let action = args.next().ok_or(DENIED)?;
    if args.next().is_some() {
        return Err(DENIED.into());
    }
    let caller = caller::Caller::capture(caller::Source::Git)?;
    // Git also offers to store or erase credentials. Only the operation's
    // short-lived private git-credential-cache is allowed to retain them.
    if action == "store" || action == "erase" {
        return Ok(());
    }
    if action != "get" {
        return Err(DENIED.into());
    }
    let url = env::var(git::REPOSITORY).map_err(|_| DENIED)?;
    let mut request = Zeroizing::new(String::with_capacity(16385));
    io::stdin().take(16385).read_to_string(&mut request)?;
    if request.len() > 16384 || !git::matches_request(&url, &request) {
        return Err(DENIED.into());
    }
    drop(request);
    let ask = |field| {
        caller.validate()?;
        let (Answer::Input(value), receipt) =
            dialog::request_on(dialog::channel(Role::Git, b'P')?, field)?
        else {
            return Err(io::Error::from(DENIED));
        };
        caller.validate()?;
        if value.expose_secret(|s| s.is_empty() || s.contains(['\n', '\r', '\0'])) {
            return Err(DENIED.into());
        }
        Ok((value, receipt))
    };
    let (username, received) = ask(Dialog::GitUsername)?;
    received.sent();
    let (password, received) = ask(Dialog::GitPassword)?;
    let mut response = memory::response_file()?;
    caller.validate_response(&response)?;
    response.write_all(b"username=")?;
    askpass::respond(username, &mut response).map_err(|_| DENIED)?;
    response.write_all(b"password=")?;
    askpass::respond(password, &mut response).map_err(|_| DENIED)?;
    response.write_all(b"\n")?;
    received.sent();
    Ok(())
}

fn main() -> ExitCode {
    if run().is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
