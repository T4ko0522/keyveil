//! AppImage's explicit, system-wide service installer.
mod config;
mod host;
mod install;
mod plan;
mod units;
use config::Config;
use std::{env, fs, io, process::ExitCode};

const USAGE: &str = "Usage: Keyveil.AppImage services plan CONFIG | install CONFIG | uninstall";
const PROXY: &str = "/usr/lib/systemd/systemd-socket-proxyd";

fn run() -> io::Result<()> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [op, path] if op == "plan" => {
            let config = Config::read(fs::File::open(path)?)?;
            plan::Plan::new(&config, PROXY)?.print();
            Ok(())
        }
        [op, path] if op == "install" => install::install(path.as_ref()),
        [op] if op == "uninstall" => install::uninstall(),
        [op] if op == "--help" => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(io::Error::other(USAGE)),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("keyveil services: {e}");
            ExitCode::FAILURE
        }
    }
}
