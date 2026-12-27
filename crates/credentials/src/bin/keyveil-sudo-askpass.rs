mod caller;
mod desktop;

fn main() -> std::process::ExitCode {
    desktop::run(keyveil_credentials::askpass::Source::Sudo)
}
