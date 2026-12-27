use keyveil_credentials::{askpass, display::RuneUi};
use std::{env, process::ExitCode};

pub fn run(source: askpass::Source) -> ExitCode {
    if keyveil_credentials::memory::protect().is_err() {
        return ExitCode::FAILURE;
    }
    let mut args = env::args_os().skip(1);
    let Some(prompt) = args.next().and_then(|arg| arg.into_string().ok()) else {
        return ExitCode::FAILURE;
    };
    if args.next().is_some() {
        return ExitCode::FAILURE;
    }
    let issuer = match source {
        askpass::Source::Git => super::caller::Source::Git,
        askpass::Source::Sudo => super::caller::Source::Sudo,
        askpass::Source::Ssh => super::caller::Source::Ssh,
    };
    let Ok(caller) = super::caller::Caller::capture(issuer) else {
        return ExitCode::FAILURE;
    };
    let Ok(ui) = RuneUi::load() else {
        return ExitCode::FAILURE;
    };
    let Some(answer) = ui.askpass_input(source, &prompt) else {
        return ExitCode::FAILURE;
    };
    if caller.validate().is_err() {
        return ExitCode::FAILURE;
    }
    let Ok(mut response) = keyveil_credentials::memory::response_file() else {
        return ExitCode::FAILURE;
    };
    match askpass::respond(answer, &mut response) {
        Ok(()) => {
            ui.response_sent();
            ExitCode::SUCCESS
        }
        Err(_) => ExitCode::FAILURE,
    }
}
