#![cfg_attr(not(test), forbid(unsafe_code))]

mod comparison;
mod diagnostics;
mod display;
mod execution;
mod export;
mod history;
mod mcp;
pub mod plugin;
mod plugins;
pub mod request;
mod session;
mod status;
use keyveil_daemon::{logind::DisplayTarget, streams};
mod sudo;
mod terminal;
use keyveil_agent::{
    Invocation, identify_current,
    preview::{Binding, ProviderAdapter, ProviderPlan},
};
use keyveil_core::{Config, japanese, xdg_dir};
use keyveil_history::{History, Observation, Record};
use std::{
    env,
    io::{self, Write},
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
fn journal_command(follow: bool) -> Command {
    let mut cmd = keyveil_core::host::Program::Journalctl.command();
    cmd.args(["--user", "--unit=keyveild.service", "--no-pager"]);
    if follow {
        cmd.arg("--follow");
    }
    cmd
}
fn run() -> io::Result<u8> {
    let args = env::args_os()
        .skip(1)
        .map(|s| s.into_string().map_err(|_| io::ErrorKind::InvalidInput))
        .collect::<Result<Vec<_>, _>>()?;
    let (cmd, rest) = args.split_first().ok_or(io::ErrorKind::InvalidInput)?;
    match (cmd.as_str(), rest) {
        ("sudo-broker", [uid, selector, endpoint]) => {
            let target = DisplayTarget::parse(selector, endpoint)?;
            return display::server::start(uid, target).map(|_| 0);
        }
        ("sudo-display", [uid, selector]) => {
            return display::server::serve(uid, selector).map(|_| 0);
        }
        _ => (),
    }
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
    if cmd == "plugins" {
        return plugins::run(rest);
    }
    if cmd == "agents" {
        return keyveil_agent::setup::run(rest, &export::cli_path()?);
    }
    if cmd == "pre-tool-use"
        && (rest == ["claude"] || rest == ["codex"] || rest == ["opencode"] || rest == ["pi"])
    {
        return Ok(keyveil_agent::pre_tool::run(&rest[0]));
    }
    if cmd == "claude-hook" && rest.is_empty() {
        keyveil_agent::claude_hook::run();
        return Ok(0);
    }
    if cmd == "export"
        && let [kind] = rest
    {
        export::write(kind, &mut io::stdout().lock())?;
        return Ok(0);
    }
    if matches!(cmd.as_str(), "doctor" | "integrations") {
        return diagnostics::run(cmd, rest);
    }
    if cmd == "logs" && (rest.is_empty() || rest == ["--follow"]) {
        let status = journal_command(!rest.is_empty()).status()?;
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
        let mut client = keyveil_daemon::Client::connect(&keyveil_daemon::socket_path()?)?;
        return match client.send(&keyveil_daemon::Command::Focus)? {
            keyveil_daemon::Event::Focused => Ok(0),
            _ => Ok(1),
        };
    }
    if cmd == "reload" && rest.is_empty() {
        status::reload(&keyveil_daemon::socket_path()?)?;
        return Ok(0);
    }
    if cmd == "status" {
        status::show(
            &keyveil_daemon::socket_path()?,
            rest,
            &mut io::stdout().lock(),
        )?;
        return Ok(0);
    }
    let config = Config::load()?;
    if cmd == "mcp" && rest.is_empty() {
        return mcp::serve(config);
    }
    if cmd == "mcp-sudo" {
        return mcp::worker(config, rest);
    }
    if cmd == "notify" {
        use display::TouchSource;
        let source = match rest {
            [] => TouchSource::WaitingFile,
            [flag] if flag == "--openpgp" => TouchSource::OpenPgp,
            [flag, id]
                if flag == "--request-id"
                    && (1..=128).contains(&id.len())
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) =>
            {
                TouchSource::Selection(id.clone())
            }
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        };
        return Ok(display::notification(config.theme, config.overlay, source));
    }
    match cmd.as_str() {
        "history" => {
            let store = History::new(xdg_dir("XDG_STATE_HOME", ".local/state")?, config.audit);
            history::show(store, rest, now_ms() / 1000)?;
            Ok(0)
        }
        "sudo" => {
            let inv = Invocation::parse(rest, env::current_dir()?)
                .map_err(|_| io::ErrorKind::InvalidInput)?;
            run_sudo(config, inv, None)
        }
        _ => Err(io::ErrorKind::InvalidInput.into()),
    }
}

fn run_sudo(
    config: Config,
    inv: Invocation,
    provider: Option<&dyn ProviderAdapter>,
) -> io::Result<u8> {
    let (report, history_failed) = match run_request(config, inv, provider, None)? {
        RequestResult::ReceiptFailed(error) => return Err(error),
        RequestResult::Finished {
            report,
            history_failed,
        } => (report, history_failed),
    };
    if history_failed {
        let warning = if japanese() {
            "終了履歴の保存に失敗しました。"
        } else {
            "Could not save history for the completed request."
        };
        let _ = writeln!(io::stderr().lock(), "{warning}");
    }
    Ok(report.status())
}

enum RequestResult {
    // No display or execution exists until the receipt has been saved.
    ReceiptFailed(io::Error),
    Finished {
        report: execution::Report,
        history_failed: bool,
    },
}

fn run_request(
    config: Config,
    inv: Invocation,
    provider: Option<&dyn ProviderAdapter>,
    control: Option<std::sync::Arc<std::os::unix::net::UnixStream>>,
) -> io::Result<RequestResult> {
    let id = keyveil_daemon::new_request_id()?;
    let start = Instant::now();
    let plan = provider
        .map(|adapter| {
            ProviderPlan::bind(&Binding::new(&id, &inv), adapter).ok_or(io::ErrorKind::InvalidData)
        })
        .transpose()?;
    // An elevation plugin may be called directly from a terminal. It must not
    // participate in an AI session's authentication cache or comparison broker.
    let cache = provider.is_none() && config.agent_sudo.use_auth_cache;
    let store = History::new(xdg_dir("XDG_STATE_HOME", ".local/state")?, config.audit);
    let identity = identify_current(&inv, &config.agent_sudo);
    let mut row = Record::received(&id, now_ms() / 1000, &inv, identity, cache);
    if provider.is_some() {
        row.kind = "plugin-sudo".into();
    }
    let record = |row| match control.as_deref() {
        Some(stream) => {
            store.record_interruptible(row, mcp::AUDIT_LOCK_TIMEOUT, || mcp::withdrawn(stream))
        }
        None => store.record(row),
    };
    if let Err(error) = record(row.clone()) {
        return Ok(RequestResult::ReceiptFailed(error));
    }
    let mut state = display::agent(&inv, &row.identity, cache, config.theme);
    state.sudo_auth_mode = config.agent_sudo.auth_mode;
    if row.identity.harness.source == keyveil_agent::Source::Unknown
        && let Some(keyveil_agent::preview::Source::Provider { tool, .. }) =
            plan.as_ref().map(|plan| &plan.source)
    {
        state.heading = Some(tool.clone());
        state.sources = None;
    }
    let previous = provider
        .is_none()
        .then(|| comparison::previous(&inv))
        .flatten();
    display::review::attach(&mut state, &inv, &id, previous, plan);
    let mut execution = if provider.is_some() {
        execution::Execution::plugin(inv)
    } else {
        execution::Execution::new(inv, cache)
    };
    execution.control = control.clone();
    let report = display::show(id, state, row.identity.clone(), execution);
    row.timestamp = now_ms() / 1000;
    row.event = Observation::Finished {
        result: report.result,
        elapsed_ms: start.elapsed().as_millis() as u64,
        exit_code: report.code,
        reason: report.reason,
    };
    // Once execution has finished, an audit error cannot change its outcome.
    Ok(RequestResult::Finished {
        report,
        history_failed: record(row).is_err(),
    })
}

#[test]
fn journal_uses_the_configured_binary_and_only_the_daemon_unit() {
    for follow in [false, true] {
        let cmd = journal_command(follow);
        assert_eq!(
            cmd.get_program(),
            keyveil_core::host::Program::Journalctl.path()
        );
        let mut expected = vec!["--user", "--unit=keyveild.service", "--no-pager"];
        if follow {
            expected.push("--follow");
        }
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), expected);
    }
}
pub fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            let msg = match (japanese(), e.kind()) {
                (true, io::ErrorKind::InvalidInput) => {
                    "引数を確認してください。keyveil sudo --impact 説明 -- /絶対パス [引数…] | history | preview | focus | plugins list|apply | config check | reload | status [--watch] [--json] | logs [--follow] | doctor [--json] | integrations [--json] | export git-signing|systemd"
                }
                (false, io::ErrorKind::InvalidInput) => {
                    "Usage: keyveil sudo --impact TEXT -- /absolute/path [args…] | history | preview | focus | plugins list|apply | config check | reload | status [--watch] [--json] | logs [--follow] | doctor [--json] | integrations [--json] | export git-signing|systemd"
                }
                (true, _) => "Keyveil の設定または入出力を確認してください。",
                _ => "Check Keyveil configuration and I/O.",
            };
            eprintln!("{msg}");
            ExitCode::from(2)
        }
    }
}
