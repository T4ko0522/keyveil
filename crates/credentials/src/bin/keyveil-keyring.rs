#[path = "keyring/native.rs"]
mod native;
#[path = "keyring/spawner.rs"]
mod spawner;
#[path = "keyring/ui.rs"]
mod ui;

fn main() -> std::process::ExitCode {
    if keyveil_credentials::memory::protect().is_err() {
        return std::process::ExitCode::FAILURE;
    }
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let result = if args.is_empty() {
        native::run()
    } else {
        Err("Unsupported arguments".into())
    };
    if result.is_err() {
        eprintln!("keyveil-keyring: unable to register or serve prompts");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
