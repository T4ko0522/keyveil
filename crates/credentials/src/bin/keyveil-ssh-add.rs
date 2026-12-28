//! Add or remove a registered identity in the private agent.
use keyveil_credentials::managed::{self, DENIED, ssh::Operation};
use std::{env, io, process::ExitCode};

fn run() -> io::Result<u8> {
    let args = env::args_os()
        .skip(1)
        .map(|arg| arg.into_string().map_err(|_| DENIED))
        .collect::<Result<Vec<_>, _>>()?;
    let operation = match args.as_slice() {
        [key] => Operation::Add { key: key.clone() },
        [flag, key] if flag == "-d" => Operation::Remove { key: key.clone() },
        [flag, key] if flag == "-T" => Operation::Test { key: key.clone() },
        _ => return Err(DENIED.into()),
    };
    managed::Operation::Ssh(operation).run(&io::stdin(), &io::stdout(), |_| Err(DENIED.into()))
}
fn main() -> ExitCode {
    run().map(ExitCode::from).unwrap_or(ExitCode::FAILURE)
}
