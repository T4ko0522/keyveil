use keyveil_credentials::{askpass, display::RuneUi};
use std::{env, process::ExitCode};

fn main() -> ExitCode {
    if run().is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn run() -> Result<(), ()> {
    let mut args = env::args_os().skip(1);
    let prompt = args.next().ok_or(())?.into_string().map_err(|_| ())?;
    if args.next().is_some() {
        return Err(());
    }
    let mode = match env::var("SSH_ASKPASS_PROMPT") {
        Ok(value) if matches!(value.as_str(), "confirm" | "none") => Some(value),
        Err(env::VarError::NotPresent) => None,
        _ => return Err(()),
    };
    let mut ui = RuneUi::load().map_err(|_| ())?;
    askpass::run(
        mode.as_deref(),
        &prompt,
        &mut ui,
        &mut std::io::stdout().lock(),
    )
    .map_err(|_| ())
}
