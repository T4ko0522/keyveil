use std::process::ExitCode;

fn main() -> ExitCode {
    let error = keyveil_plugin_nh::run();
    eprintln!("nh: {error}");
    ExitCode::FAILURE
}
