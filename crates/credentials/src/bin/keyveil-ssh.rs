//! SSH authentication remains in the protected service. Connection completion
//! requires OpenSSH's post-authentication callback on that operation.
use keyveil_credentials::{
    managed::{self, DENIED, Progress, ssh},
    signing::{self, SigningDisplay},
};
use keyveil_overlay::CredentialOperation;
use std::{env, io, process::ExitCode};

fn run() -> io::Result<u8> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    if signing::run_display(&args, CredentialOperation::Ssh) {
        return Ok(0);
    }
    let args = args
        .into_iter()
        .map(|s| s.into_string().map_err(|_| DENIED))
        .collect::<Result<Vec<_>, _>>()?;
    let operation = ssh::parse(&args)?;
    let mut panel = SigningDisplay::default();
    let mut connected = false;
    let code = managed::Operation::Ssh(operation).run(&io::stdin(), &io::stdout(), |progress| {
        match progress {
            Progress::Touch if !connected => panel.touch(),
            Progress::Connected if !connected => {
                connected = true;
                panel.complete();
            }
            _ => return Err(DENIED.into()),
        }
        Ok(())
    })?;
    if code == 0 && !connected {
        return Err(DENIED.into());
    }
    Ok(code)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(_) => {
            eprintln!("Keyveil: managed SSH connection unavailable");
            ExitCode::from(255)
        }
    }
}
