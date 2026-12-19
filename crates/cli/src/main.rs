mod display;
mod history;
use keyveil_agent::{Invocation, identify_current};
use keyveil_core::{Config, Outcome, japanese, xdg_dir};
use keyveil_history::{History, Observation, Reason, Record};
use std::{
    env, io,
    process::{Command, ExitCode},
    time::{Instant, SystemTime, UNIX_EPOCH},
};
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn request_id() -> String {
    format!("{}-{}", now_ms(), std::process::id())
}
fn run() -> io::Result<u8> {
    let args = env::args_os()
        .skip(1)
        .map(|s| s.into_string().map_err(|_| io::ErrorKind::InvalidInput))
        .collect::<Result<Vec<_>, _>>()?;
    let (cmd, rest) = args.split_first().ok_or(io::ErrorKind::InvalidInput)?;
    if cmd == "claude-hook" && rest.is_empty() {
        keyveil_agent::claude_hook::run();
        return Ok(0);
    }
    if cmd == "logs" && (rest.is_empty() || rest == ["--follow"]) {
        let status = Command::new("journalctl")
            .args(["--user", "--unit=keyveild.service", "--no-pager"])
            .args(rest)
            .status()?;
        return Ok(status.code().unwrap_or(1) as u8);
    }
    let config = Config::load()?;
    if cmd == "notify" && rest.is_empty() {
        return Ok(display::notification(config.theme, config.overlay.output));
    }
    let store = History::new(xdg_dir("XDG_STATE_HOME", ".local/state")?, config.audit);
    match cmd.as_str() {
        "history" => {
            history::show(store, rest, now_ms() / 1000)?;
            Ok(0)
        }
        "sudo" => {
            let inv = Invocation::parse(rest, env::current_dir()?)
                .map_err(|_| io::ErrorKind::InvalidInput)?;
            let identity = identify_current(&inv);
            let id = request_id();
            let start = Instant::now();
            let cache = config.agent_sudo.use_auth_cache;
            let mut row = Record::received(&id, now_ms() / 1000, &inv, identity, cache);
            store.record(row.clone())?;
            let state = display::agent(&inv, &row.identity, cache, config.theme);
            let reason = display::show(id, state, config.overlay.output, None);
            let result = match reason {
                Reason::User => Outcome::Cancelled,
                Reason::LeaseLost => Outcome::Disconnected,
                Reason::Deadline => Outcome::Expired,
                _ => Outcome::Failed,
            };
            row.timestamp = now_ms() / 1000;
            row.event = Observation::Finished {
                result,
                elapsed_ms: start.elapsed().as_millis() as u64,
                exit_code: None,
                reason: Some(reason),
            };
            store.record(row)?;
            eprintln!(
                "{}",
                if japanese() {
                    "Keyveil はコマンドを起動しませんでした。特権実行は検証完了まで無効です。"
                } else {
                    "Command not started. Privileged execution is disabled pending verification."
                }
            );
            Ok(1)
        }
        _ => Err(io::ErrorKind::InvalidInput.into()),
    }
}
fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            let msg = match (japanese(), e.kind()) {
                (true, io::ErrorKind::InvalidInput) => {
                    "引数を確認してください。keyveil sudo --impact 説明 -- /絶対パス [引数…] | history | logs [--follow]"
                }
                (false, io::ErrorKind::InvalidInput) => {
                    "Usage: keyveil sudo --impact TEXT -- /absolute/path [args…] | history | logs [--follow]"
                }
                (true, _) => "Keyveil の設定または入出力を確認してください。",
                _ => "Check Keyveil configuration and I/O.",
            };
            eprintln!("{msg}");
            ExitCode::from(2)
        }
    }
}
