#![forbid(unsafe_code)]

#[path = "ssh_sudo/client.rs"]
mod client;
#[path = "ssh_sudo/request.rs"]
mod request;
#[path = "ssh_sudo/server.rs"]
mod server;
#[path = "ssh_sudo/wire.rs"]
mod wire;

use client::ResultCode;
use std::{env, process::ExitCode};

fn main() -> ExitCode {
    let Ok(args) = env::args_os()
        .skip(1)
        .map(|s| s.into_string())
        .collect::<Result<Vec<_>, _>>()
    else {
        return ExitCode::from(2);
    };
    if args == ["--serve"] {
        return if server::serve().is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let Ok(request) = request::Request::parse(&args) else {
        eprintln!(
            "keyveil-ssh-sudo --host HOST [--port PORT] --login LOGIN [--user USER] --cwd /DIR --impact TEXT -- /PROGRAM [ARG…]"
        );
        return ExitCode::from(2);
    };
    match client::run(request) {
        Ok(ResultCode::Exited(code)) => {
            eprintln!("SSH · sudo exit {code}");
            ExitCode::from(code)
        }
        Ok(ResultCode::Unknown) => {
            eprintln!(
                "SSH · {}",
                if keyveil_core::japanese() {
                    "結果不明"
                } else {
                    "Outcome unknown"
                }
            );
            ExitCode::from(125)
        }
        Ok(ResultCode::Denied) | Err(_) => {
            eprintln!(
                "SSH · {}",
                if keyveil_core::japanese() {
                    "実行を承認できませんでした"
                } else {
                    "Request not approved"
                }
            );
            ExitCode::FAILURE
        }
    }
}
