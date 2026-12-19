use keyveil_credentials::{display::RuneUi, pinentry};
use std::{io, process::ExitCode};

fn main() -> ExitCode {
    let Ok(mut ui) = RuneUi::load() else {
        return ExitCode::FAILURE;
    };
    // No verified card counter is available from the Assuan prompt alone.
    match pinentry::run(
        io::stdin().lock(),
        &mut io::stdout().lock(),
        &mut ui,
        || None,
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
