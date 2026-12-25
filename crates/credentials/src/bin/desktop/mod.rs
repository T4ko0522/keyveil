use keyveil_credentials::{askpass, display::RuneUi};
use std::{env, io, process::ExitCode};

pub fn run(source: askpass::Source) -> ExitCode {
    let mut args = env::args_os().skip(1);
    let Some(prompt) = args.next().and_then(|arg| arg.into_string().ok()) else {
        return ExitCode::FAILURE;
    };
    if args.next().is_some() {
        return ExitCode::FAILURE;
    }
    let Ok(ui) = RuneUi::load() else {
        return ExitCode::FAILURE;
    };
    let Some(answer) = ui.askpass_input(source, &prompt) else {
        return ExitCode::FAILURE;
    };
    match askpass::respond(answer, &mut io::stdout().lock()) {
        Ok(()) => {
            ui.response_sent();
            ExitCode::SUCCESS
        }
        Err(_) => ExitCode::FAILURE,
    }
}
