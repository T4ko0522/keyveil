mod comparison;
mod display;
mod execution;
mod history;
mod session;
mod status;
mod streams;
mod sudo;
mod terminal;
use keyveil_agent::{Invocation, identify_current};
use keyveil_core::{Config, japanese, xdg_dir};
use keyveil_history::{History, Observation, Record};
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
    if cmd == "comparison-server" && rest.len() == 2 {
        comparison::serve()?;
        return Ok(0);
    }
    if cmd == "sudo-session"
        && let [dir, key] = rest
    {
        session::serve(std::path::Path::new(dir), key)?;
        return Ok(0);
    }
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
    if cmd == "preview" {
        keyveil_overlay::preview::run(rest.iter().cloned()).map_err(io::Error::other)?;
        return Ok(0);
    }
    if cmd == "config" && rest == ["check"] {
        Config::load()?;
        return Ok(0);
    }
    if cmd == "focus" && rest.is_empty() {
        let root = env::var_os("XDG_RUNTIME_DIR").ok_or(io::ErrorKind::NotFound)?;
        let mut client = keyveil_daemon::Client::connect(
            &std::path::PathBuf::from(root).join("keyveil/daemon.sock"),
        )?;
        return match client.send(&keyveil_daemon::Command::Focus)? {
            keyveil_daemon::Event::Focused => Ok(0),
            _ => Ok(1),
        };
    }
    if cmd == "reload" && rest.is_empty() {
        let root = env::var_os("XDG_RUNTIME_DIR").ok_or(io::ErrorKind::NotFound)?;
        status::reload(&std::path::PathBuf::from(root).join("keyveil/daemon.sock"))?;
        return Ok(0);
    }
    if cmd == "status" {
        let root = env::var_os("XDG_RUNTIME_DIR").ok_or(io::ErrorKind::NotFound)?;
        status::show(
            &std::path::PathBuf::from(root).join("keyveil/daemon.sock"),
            rest,
            &mut io::stdout().lock(),
        )?;
        return Ok(0);
    }
    let config = Config::load()?;
    if cmd == "notify" {
        let source = match rest {
            [] => None,
            [flag, id]
                if flag == "--request-id"
                    && (1..=128).contains(&id.len())
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) =>
            {
                Some(id.clone())
            }
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        };
        return Ok(display::notification(config.theme, config.overlay, source));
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
            let id = std::fs::read_to_string("/proc/sys/kernel/random/uuid")?
                .trim()
                .to_owned();
            let start = Instant::now();
            let cache = config.agent_sudo.use_auth_cache;
            let mut row = Record::received(&id, now_ms() / 1000, &inv, identity, cache);
            store.record(row.clone())?;
            let state = display::agent(&inv, &row.identity, cache, config.theme);
            let report = display::show(
                id,
                state,
                config.overlay,
                display::Request::Sudo(Box::new(execution::Execution::new(inv, cache))),
            );
            row.timestamp = now_ms() / 1000;
            row.event = Observation::Finished {
                result: report.result,
                elapsed_ms: start.elapsed().as_millis() as u64,
                exit_code: report.code,
                reason: report.reason,
            };
            store.record(row)?;
            Ok(report.status())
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
                    "引数を確認してください。keyveil sudo --impact 説明 -- /絶対パス [引数…] | history | preview | focus | config check | reload | status [--watch] [--json] | logs [--follow]"
                }
                (false, io::ErrorKind::InvalidInput) => {
                    "Usage: keyveil sudo --impact TEXT -- /absolute/path [args…] | history | preview | focus | config check | reload | status [--watch] [--json] | logs [--follow]"
                }
                (true, _) => "Keyveil の設定または入出力を確認してください。",
                _ => "Check Keyveil configuration and I/O.",
            };
            eprintln!("{msg}");
            ExitCode::from(2)
        }
    }
}
