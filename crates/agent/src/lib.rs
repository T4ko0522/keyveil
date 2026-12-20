//! Literal command contracts and launch sequencing. No privileged command is executed here.
mod claude;
pub mod claude_hook;
mod codex;
mod context;
mod opencode;
mod options;
mod pi;
pub mod preview;
mod provider;

use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Invocation {
    #[serde(skip)]
    pub plan: Option<preview::AgentPlan>,
    pub impact: String,
    pub executable: PathBuf,
    pub arguments: Vec<String>,
    pub cwd: PathBuf,
    pub harness: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
}
impl Invocation {
    pub fn parse(args: &[String], cwd: PathBuf) -> Result<Self, String> {
        let mut impact = None;
        let mut plan_json = None;
        let (mut harness, mut provider, mut model) = (None, None, None);
        let mut i = 0;
        while i < args.len() && args[i] != "--" {
            let target = match args[i].as_str() {
                "--impact" => &mut impact,
                "--plan-json" => &mut plan_json,
                "--harness" => &mut harness,
                "--provider" => &mut provider,
                "--model" => &mut model,
                _ => return Err("unknown option".into()),
            };
            if target.is_some() {
                return Err("duplicate option".into());
            }
            i += 1;
            *target = Some(args.get(i).ok_or("missing option value")?.clone());
            i += 1;
        }
        if args.get(i).map(String::as_str) != Some("--") {
            return Err("missing --".into());
        }
        let executable = PathBuf::from(args.get(i + 1).ok_or("missing executable")?);
        let impact = impact
            .filter(|s| !s.trim().is_empty())
            .ok_or("missing impact")?;
        if !executable.is_absolute() || !cwd.is_absolute() {
            return Err("absolute paths required".into());
        }
        use std::os::unix::ffi::OsStrExt;
        if executable.as_os_str().as_bytes().contains(&0) || cwd.as_os_str().as_bytes().contains(&0)
        {
            return Err("NUL is unsupported".into());
        }
        let invocation = Self {
            plan: plan_json
                .as_deref()
                .map(preview::AgentPlan::parse)
                .transpose()
                .map_err(str::to_owned)?,
            impact,
            executable,
            arguments: args[i + 2..].to_vec(),
            cwd,
            harness,
            provider,
            model,
        };
        if invocation
            .arguments
            .iter()
            .chain([&invocation.impact])
            .any(|s| s.contains('\0'))
        {
            return Err("NUL is unsupported".into());
        }
        Ok(invocation)
    }
    pub fn sudo_arguments(&self, use_auth_cache: bool) -> Vec<String> {
        let mut args = Vec::new();
        if !use_auth_cache {
            args.push("-k".into());
        }
        args.extend([
            "-A".into(),
            "--".into(),
            self.executable.to_string_lossy().into_owned(),
        ]);
        args.extend(self.arguments.clone());
        args
    }
    pub fn display_arguments(&self) -> String {
        std::iter::once(self.executable.to_string_lossy().into_owned())
            .chain(self.arguments.clone())
            .map(|s| format!("{s:?}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Source {
    Detected,
    Inferred,
    Declared,
    Unknown,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IdentityField {
    pub value: Option<String>,
    pub source: Source,
    pub claim: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Identity {
    pub harness: IdentityField,
    pub provider: IdentityField,
    pub model: IdentityField,
}
fn field(detected: Option<&str>, claim: Option<&str>) -> IdentityField {
    IdentityField {
        value: detected.or(claim).map(str::to_owned),
        source: if detected.is_some() {
            Source::Detected
        } else if claim.is_some() {
            Source::Declared
        } else {
            Source::Unknown
        },
        claim: claim.map(str::to_owned),
    }
}
fn harness_name(path: &Path) -> Option<&str> {
    let name = path.file_name()?.to_str()?;
    let name = if path.starts_with("/nix/store") {
        name.strip_prefix('.')
            .and_then(|n| n.strip_suffix("-wrapped"))
            .unwrap_or(name)
    } else {
        name
    };
    match name {
        "codex" | "claude" | "opencode" | "gemini" | "pi" => Some(name),
        "t3" | "t3code" | "t3code-desktop" => Some("t3code"),
        "agy" => Some("antigravity"),
        "cursor-agent" => Some("cursor"),
        _ => None,
    }
}

fn is_node(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|n| n.to_str()),
        Some("node" | "nodejs")
    )
}

fn session<'a>(path: &'a Path, args: &'a [String]) -> Option<(&'a str, &'a [String])> {
    if let Some(name) = harness_name(path) {
        return Some((name, args));
    }
    if !is_node(path) {
        return None;
    }
    // Cursor's launcher may prepend these Node flags before its script.
    let mut scripts = args;
    while let Some((flag, rest)) = scripts.split_first()
        && matches!(flag.as_str(), "--disable-sigusr1" | "--use-system-ca")
    {
        scripts = rest;
    }
    let (entry, flags) = scripts.split_first()?;
    let entry = Path::new(entry);
    if !entry.is_absolute() {
        return None;
    }
    if entry.file_name().is_some_and(|file| file == "index.js")
        && let Some(version) = entry.parent()
        && version.file_name().is_some()
        && version
            .parent()
            .is_some_and(|p| p.ends_with("cursor-agent/versions"))
    {
        return Some(("cursor", flags));
    }
    for (suffix, name) in [
        ("@google/gemini-cli/dist/index.js", "gemini"),
        ("@anthropic-ai/claude-code/cli.js", "claude"),
        ("@openai/codex/bin/codex.js", "codex"),
        ("opencode-ai/bin/opencode", "opencode"),
        ("@earendil-works/pi-coding-agent/dist/bundle/cli.js", "pi"),
        (
            "@earendil-works/pi-coding-agent/dist/bundle/rpc-entry.js",
            "pi",
        ),
        ("node_modules/t3/dist/bin.mjs", "t3code"),
    ] {
        if entry.ends_with(suffix) {
            return Some((name, flags));
        }
    }
    None
}

pub fn identify_sessions(
    sessions: &[(PathBuf, Vec<String>)],
    harness: Option<&str>,
    provider: Option<&str>,
    model: Option<&str>,
) -> Identity {
    let mut id = identify(&[], harness, provider, model);
    for (path, args) in sessions {
        if let Some((name, args)) = session(path, args) {
            resolve(
                &mut id,
                name,
                args,
                &context::Context {
                    pid: None,
                    cwd: None,
                    lookup: &|_| None,
                },
            );
            break;
        }
    }
    id
}
pub fn identify(
    ancestors: &[PathBuf],
    harness: Option<&str>,
    provider: Option<&str>,
    model: Option<&str>,
) -> Identity {
    let detected = ancestors.iter().find_map(|p| harness_name(p));
    Identity {
        harness: field(detected, harness),
        provider: field(None, provider),
        model: field(None, model),
    }
}
pub fn ancestor_executables() -> Vec<PathBuf> {
    ancestor_processes()
        .into_iter()
        .map(|(_, path)| path)
        .collect()
}
fn ancestor_processes() -> Vec<(u32, PathBuf)> {
    let mut pid = std::process::id();
    let mut result = Vec::new();
    for _ in 0..64 {
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            break;
        };
        let Some(tail) = stat.rsplit_once(')').map(|(_, tail)| tail) else {
            break;
        };
        let Some(parent) = tail
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u32>().ok())
        else {
            break;
        };
        if parent == 0 || parent == pid {
            break;
        }
        pid = parent;
        if let Ok(path) = std::fs::read_link(format!("/proc/{pid}/exe")) {
            result.push((pid, path));
        }
    }
    result
}
const MARKERS: &[(&str, &str)] = &[
    ("CODEX_THREAD_ID", "codex"),
    ("CODEX_SESSION_ID", "codex"),
    ("CLAUDECODE", "claude"),
    ("CLAUDE_CODE_SESSION_ID", "claude"),
    ("GEMINI_CLI", "gemini"),
    ("OPENCODE_SESSION_ID", "opencode"),
    ("CURSOR_AGENT", "cursor"),
    ("PI_CODING_AGENT", "pi"),
    ("PI_SESSION_ID", "pi"),
    ("T3CODE_THREAD_ID", "t3code"),
];
/// Only known session markers and routing options contribute to the identity.
pub fn identify_with_hints(
    ancestors: &[PathBuf],
    harness: Option<&str>,
    provider: Option<&str>,
    model: Option<&str>,
    environment: &[(&str, &str)],
) -> Identity {
    let mut identity = identify(ancestors, harness, provider, model);
    apply_markers(&mut identity, environment);
    let lookup = |key: &str| {
        environment
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.to_string())
    };
    resolve_hints(
        &mut identity,
        &context::Context {
            pid: None,
            cwd: None,
            lookup: &lookup,
        },
    );
    identity
}
fn apply_markers(identity: &mut Identity, environment: &[(&str, &str)]) {
    if identity.harness.source != Source::Detected {
        let mut names = environment
            .iter()
            .filter_map(|(name, value)| {
                if value.is_empty() {
                    return None;
                }
                MARKERS
                    .iter()
                    .find_map(|(key, harness)| (key == name).then_some(*harness))
            })
            .collect::<Vec<_>>();
        names.sort_unstable();
        names.dedup();
        // T3 hosts other agents. Their own session markers are more specific.
        if names.len() > 1 {
            names.retain(|name| *name != "t3code");
        }
        if names.len() == 1 {
            identity.harness.value = Some(names[0].into());
            identity.harness.source = Source::Inferred;
        }
    }
}
impl Identity {
    pub fn icon(&self) -> &str {
        if self.harness.source == Source::Detected {
            self.harness.value.as_deref().unwrap_or("?")
        } else if self.provider.source == Source::Detected {
            self.provider.value.as_deref().unwrap_or("?")
        } else {
            "?"
        }
    }
    pub fn model_label(&self, max_chars: usize) -> String {
        let model = self.model.value.as_deref().unwrap_or("モデル不明");
        if model.chars().count() <= max_chars {
            model.into()
        } else {
            model
                .chars()
                .take(max_chars.saturating_sub(1))
                .chain(std::iter::once('…'))
                .collect()
        }
    }
}

pub use keyveil_core::Outcome;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthenticationState {
    Unknown,
    Accepted,
    Rejected,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionState {
    NotStarted,
    LaunchRequested,
    Running,
    CancellationRequested,
    Finished(Outcome),
}
/// A launch gate has a single owner and cannot be duplicated.
/// ```compile_fail
/// let gate = keyveil_agent::LaunchGate::new(false);
/// let duplicate = gate.clone();
/// ```
#[derive(Debug)]
pub struct LaunchGate {
    deadline: Option<u64>,
    remaining: u64,
    cancelled: bool,
    execution: ExecutionState,
    authentication: AuthenticationState,
    exit_code: Option<i32>,
}
impl LaunchGate {
    pub fn new(cache: bool) -> Self {
        Self {
            deadline: None,
            remaining: if cache { 3000 } else { 0 },
            cancelled: false,
            execution: ExecutionState::NotStarted,
            authentication: AuthenticationState::Unknown,
            exit_code: None,
        }
    }
    pub fn presented(&mut self, timestamp: Option<u64>, now_ms: u64) -> Result<(), &'static str> {
        if timestamp.is_none()
            || self.cancelled
            || self.execution != ExecutionState::NotStarted
            || self.deadline.is_some()
        {
            return Err("presentation rejected");
        }
        self.deadline = Some(now_ms.saturating_add(self.remaining));
        Ok(())
    }
    pub fn hold(&mut self, now_ms: u64) {
        if self.execution == ExecutionState::NotStarted {
            self.remaining = self.remaining_ms(now_ms);
            self.deadline = None;
        }
    }
    pub fn remaining_ms(&self, now_ms: u64) -> u64 {
        self.deadline
            .map_or(self.remaining, |deadline| deadline.saturating_sub(now_ms))
    }
    pub fn needs_presentation(&self) -> bool {
        !self.cancelled && self.execution == ExecutionState::NotStarted && self.deadline.is_none()
    }
    pub fn ready(&self, now_ms: u64) -> bool {
        !self.cancelled
            && self.execution == ExecutionState::NotStarted
            && self.deadline.is_some_and(|d| now_ms >= d)
    }
    pub fn cancel(&mut self) {
        if matches!(self.execution, ExecutionState::Finished(_)) {
            return;
        }
        self.cancelled = true;
        self.execution = if self.execution == ExecutionState::NotStarted {
            ExecutionState::Finished(Outcome::Cancelled)
        } else {
            ExecutionState::CancellationRequested
        };
    }
    /// Commits the launch attempt. Target execution still needs a separate observation.
    pub fn mark_started(&mut self, now_ms: u64) -> Result<(), &'static str> {
        if !self.ready(now_ms) {
            return Err("launch prohibited");
        }
        self.execution = ExecutionState::LaunchRequested;
        Ok(())
    }
    pub fn execution(&self) -> ExecutionState {
        self.execution
    }
    pub fn authentication(&self) -> AuthenticationState {
        self.authentication
    }
    pub fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }
    pub fn observe_execution_started(&mut self) -> Result<(), &'static str> {
        if self.execution != ExecutionState::LaunchRequested
            || self.authentication == AuthenticationState::Rejected
        {
            return Err("start observation out of order");
        }
        self.execution = ExecutionState::Running;
        Ok(())
    }
    pub fn observe_authentication(&mut self, accepted: bool) -> Result<(), &'static str> {
        if self.authentication != AuthenticationState::Unknown
            || self.execution != ExecutionState::LaunchRequested
        {
            return Err("authentication observation out of order");
        }
        self.authentication = if accepted {
            AuthenticationState::Accepted
        } else {
            AuthenticationState::Rejected
        };
        Ok(())
    }
    pub fn observe_exit(&mut self, status: ExitStatus) -> Result<(), &'static str> {
        let outcome = match self.execution {
            ExecutionState::Running if status.success() => Outcome::Success,
            ExecutionState::Running => Outcome::Failed,
            ExecutionState::LaunchRequested
                if self.authentication == AuthenticationState::Rejected && !status.success() =>
            {
                Outcome::Failed
            }
            ExecutionState::LaunchRequested | ExecutionState::CancellationRequested => {
                Outcome::Unknown
            }
            _ => return Err("exit observation out of order"),
        };
        self.exit_code = status.code();
        self.execution = ExecutionState::Finished(outcome);
        Ok(())
    }
    pub fn observe_stopped(&mut self, confirmed: bool) -> Result<(), &'static str> {
        if self.execution != ExecutionState::CancellationRequested {
            return Err("stop observation out of order");
        }
        self.execution = ExecutionState::Finished(if confirmed {
            Outcome::Cancelled
        } else {
            Outcome::Unknown
        });
        Ok(())
    }
}

/// Test boundary for nonprivileged child processes. Production sudo remains disabled.
pub struct DirectChild {
    child: Child,
    cancellation_requested: bool,
}
#[derive(Debug)]
pub struct Cancellation {
    pub child_status: ExitStatus,
    pub group_gone: bool,
}
impl DirectChild {
    pub fn spawn(
        invocation: &Invocation,
        gate: &mut LaunchGate,
        now_ms: u64,
    ) -> std::io::Result<Self> {
        gate.mark_started(now_ms).map_err(std::io::Error::other)?;
        use std::os::unix::process::CommandExt;
        let child = Command::new(&invocation.executable)
            .args(&invocation.arguments)
            .current_dir(&invocation.cwd)
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let child = match child {
            Ok(child) => child,
            Err(error) => {
                gate.execution = ExecutionState::Finished(Outcome::Unknown);
                return Err(error);
            }
        };
        Ok(Self {
            child,
            cancellation_requested: false,
        })
    }
    pub fn cancel(&mut self) -> std::io::Result<ExitStatus> {
        let result = self.cancel_group()?;
        if !result.group_gone {
            return Err(std::io::Error::other("process group stop unconfirmed"));
        }
        Ok(result.child_status)
    }
    pub fn take_stdout(&mut self) -> Option<std::process::ChildStdout> {
        self.child.stdout.take()
    }
    pub fn cancel_group(&mut self) -> std::io::Result<Cancellation> {
        if self.cancellation_requested {
            return Err(std::io::Error::other("cancellation already requested"));
        }
        self.cancellation_requested = true;
        let group = -(self.child.id() as i32);
        // The group was created for this child before exec. No host group is targeted.
        let result = unsafe { libc::kill(group, libc::SIGKILL) };
        if result != 0 && std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH) {
            return Err(std::io::Error::last_os_error());
        }
        let child_status = self.child.wait()?;
        // Zombies or descendants that changed groups prevent a general stop guarantee.
        let group_gone = unsafe { libc::kill(group, 0) } != 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        Ok(Cancellation {
            child_status,
            group_gone,
        })
    }
    pub fn wait(self) -> std::io::Result<std::process::Output> {
        self.child.wait_with_output()
    }
    pub fn wait_observed(self, gate: &mut LaunchGate) -> std::io::Result<std::process::Output> {
        match self.wait() {
            Ok(output) => {
                gate.observe_exit(output.status)
                    .map_err(std::io::Error::other)?;
                Ok(output)
            }
            Err(error) => {
                gate.execution = ExecutionState::Finished(Outcome::Unknown);
                Err(error)
            }
        }
    }
}

/// Detect the nearest known harness and consume only its supported public session flags.
/// Failed reads leave the corresponding information unknown or explicitly declared.
pub fn identify_current(inv: &Invocation) -> Identity {
    let hints = MARKERS
        .iter()
        .map(|(key, _)| key)
        .filter(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()))
        .map(|name| (*name, "present"))
        .collect::<Vec<_>>();
    identify_processes(inv, &ancestor_processes(), &hints, |pid, exe| {
        use std::io::Read;
        use zeroize::Zeroizing;
        // Bounded, transient buffer. Neither raw arguments nor environment values
        // are retained in the returned identity or sent to logs.
        let mut bytes = Zeroizing::new(Vec::new());
        std::fs::File::open(format!("/proc/{pid}/cmdline"))
            .ok()?
            .take(65537)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() > 65536
            || std::fs::read_link(format!("/proc/{pid}/exe"))
                .ok()?
                .as_path()
                != exe
        {
            return None;
        }
        let args = bytes
            .split(|b| *b == 0)
            .skip(1)
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect::<Vec<_>>();
        Some(Zeroizing::new(args))
    })
}
fn identify_processes(
    inv: &Invocation,
    processes: &[(u32, PathBuf)],
    hints: &[(&str, &str)],
    mut read_args: impl FnMut(u32, &std::path::Path) -> Option<zeroize::Zeroizing<Vec<String>>>,
) -> Identity {
    let mut id = identify(
        &[],
        inv.harness.as_deref(),
        inv.provider.as_deref(),
        inv.model.as_deref(),
    );
    apply_markers(&mut id, hints);
    for (pid, path) in processes {
        if harness_name(path).is_some() || is_node(path) {
            let args = read_args(*pid, path);
            let unreadable = args.is_none();
            let args = args.unwrap_or_default();
            // An unreadable Node entry point may hide a nested harness.
            if is_node(path) && args.first().is_none_or(String::is_empty) {
                break;
            }
            if let Some((name, args)) = session(path, &args) {
                if unreadable {
                    id.harness = field(Some(name), inv.harness.as_deref());
                    return id;
                }
                let cwd = std::fs::read_link(format!("/proc/{pid}/cwd")).ok();
                resolve(
                    &mut id,
                    name,
                    args,
                    &context::Context {
                        pid: Some(*pid),
                        cwd: cwd.as_deref(),
                        lookup: &environment,
                    },
                );
                return id;
            }
        }
    }
    resolve_hints(
        &mut id,
        &context::Context {
            pid: None,
            cwd: None,
            lookup: &environment,
        },
    );
    id
}

fn environment(key: &str) -> Option<String> {
    std::env::var_os(key).map(|v| v.into_string().unwrap_or_else(|_| "invalid".into()))
}

fn resolve_hints(id: &mut Identity, ctx: &context::Context<'_>) {
    if id.harness.source == Source::Detected {
        let name = id.harness.value.clone().unwrap();
        resolve(id, &name, &[], ctx);
    } else if id.harness.source == Source::Inferred
        && id.harness.value.as_deref() == Some("opencode")
    {
        opencode::resolve(id, &[], ctx)
    } else if id.harness.source == Source::Inferred && id.harness.value.as_deref() == Some("pi") {
        pi::resolve(id, &[], ctx)
    } else if id.harness.source == Source::Inferred && id.harness.value.as_deref() == Some("claude")
    {
        claude::resolve(id, &[], ctx)
    } else {
        provider::infer(id, provider::Route::Environment, ctx.lookup);
    }
}
fn resolve(id: &mut Identity, name: &str, args: &[String], ctx: &context::Context<'_>) {
    id.harness.value = Some(name.into());
    id.harness.source = Source::Detected;
    match name {
        "claude" => {
            claude::resolve(id, args, ctx);
            claude_hook::apply(id, ctx);
        }
        "opencode" => opencode::resolve(id, args, ctx),
        "pi" => pi::resolve(id, args, ctx),
        _ => {
            let route = options::apply(id, name, args);
            provider::infer(id, route, ctx.lookup);
        }
    }
}

/// Resolve a supplied process snapshot with the selected harness's working directory.
pub fn identify_context(
    sessions: &[(PathBuf, Vec<String>)],
    inv: &Invocation,
    environment: &[(&str, &str)],
) -> Identity {
    let mut id = identify(
        &[],
        inv.harness.as_deref(),
        inv.provider.as_deref(),
        inv.model.as_deref(),
    );
    let lookup = |key: &str| {
        environment
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.to_string())
    };
    let ctx = context::Context {
        pid: None,
        cwd: Some(&inv.cwd),
        lookup: &lookup,
    };
    if let Some((name, args)) = sessions.iter().find_map(|(path, args)| session(path, args)) {
        resolve(&mut id, name, args, &ctx);
    } else {
        apply_markers(&mut id, environment);
        resolve_hints(&mut id, &ctx);
    }
    id
}

#[cfg(test)]
mod current_tests {
    use super::*;
    fn invocation() -> Invocation {
        Invocation::parse(
            &["--impact", "test", "--", "/bin/echo"].map(String::from),
            "/tmp".into(),
        )
        .unwrap()
    }
    #[test]
    fn unreadable_node_never_borrows_outer_model() {
        let id = identify_processes(
            &invocation(),
            &[(1, "/bin/node".into()), (2, "/bin/codex".into())],
            &[],
            |pid, _| (pid == 2).then(|| zeroize::Zeroizing::new(vec!["-m".into(), "gpt-5".into()])),
        );
        assert_eq!(id.model.source, Source::Unknown);
    }
    #[test]
    fn reads_only_nearest_harness_args() {
        let inv = invocation();
        let id = identify_processes(
            &inv,
            &[
                (1, "/bin/bash".into()),
                (2, "/bin/codex".into()),
                (3, "/bin/codex".into()),
            ],
            &[],
            |pid, _| {
                assert_eq!(pid, 2);
                Some(zeroize::Zeroizing::new(vec![
                    "--model".into(),
                    "gpt-5.5".into(),
                ]))
            },
        );
        assert_eq!(id.model.source, Source::Inferred);
        let id = identify_processes(
            &inv,
            &[(2, "/bin/claude".into()), (3, "/bin/codex".into())],
            &[],
            |pid, _| {
                assert_eq!(pid, 2);
                None
            },
        );
        assert_eq!(id.model.source, Source::Unknown);
    }
    #[test]
    fn failed_reads_and_hints_preserve_claims_without_argv_retention() {
        let mut inv = invocation();
        inv.model = Some("claimed-model".into());
        let id = identify_processes(&inv, &[(2, "/bin/codex".into())], &[], |_, _| None);
        assert_eq!(id.model.source, Source::Declared);
        let id = identify_processes(&inv, &[], &[("CODEX_THREAD_ID", "present")], |_, _| {
            panic!("unexpected argv read")
        });
        assert_eq!(id.harness.source, Source::Inferred);
    }
}

#[cfg(test)]
mod hold_tests {
    use super::*;
    #[test]
    fn holding_requires_another_presentation_and_resumes_remaining_time() {
        for cache in [false, true] {
            let mut gate = LaunchGate::new(cache);
            gate.presented(Some(0), 0).unwrap();
            gate.hold(1000);
            assert!(!gate.ready(9000));
            assert!(gate.presented(None, 9000).is_err());
            gate.presented(Some(9000), 9000).unwrap();
            if cache {
                assert_eq!(gate.remaining_ms(9000), 2000);
                assert!(!gate.ready(10999));
            }
            assert!(gate.ready(11000));
            gate.mark_started(11000).unwrap();
            gate.hold(12000);
            assert_eq!(gate.execution(), ExecutionState::LaunchRequested);
        }
    }
    #[test]
    fn repeated_hold_preserves_time_and_second_hold_deducts_only_visible_time() {
        let mut gate = LaunchGate::new(true);
        gate.hold(50);
        gate.presented(Some(100), 100).unwrap();
        gate.hold(600);
        gate.hold(9000);
        assert_eq!(gate.remaining_ms(9000), 2500);
        gate.presented(Some(10000), 10000).unwrap();
        gate.hold(10500);
        assert_eq!(gate.remaining_ms(20000), 2000);
        gate.presented(Some(30000), 30000).unwrap();
        assert!(!gate.ready(31999));
        assert!(gate.ready(32000));
    }
    #[test]
    fn cancellation_during_hold_cannot_be_resumed() {
        let mut gate = LaunchGate::new(true);
        gate.presented(Some(0), 0).unwrap();
        gate.hold(1000);
        gate.cancel();
        assert!(gate.presented(Some(10000), 10000).is_err());
        assert!(!gate.ready(20000));
    }
}
