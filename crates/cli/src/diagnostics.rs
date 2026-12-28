//! Read-only inventory. Never emit discovered paths, environment values or client output.
mod credentials;
mod pam;
use keyveil_core::{Config, host::Program, monitors, usb};
use keyveil_daemon::{State, StatusClient, WaitingFile};
use std::{
    collections::BTreeMap,
    env,
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
};

type Report = BTreeMap<&'static str, &'static str>;
fn read_config(path: &Path) -> io::Result<String> {
    use std::io::Read;
    let file = keyveil_core::host::open_regular(path)?;
    let mut text = String::new();
    if file.take(65537).read_to_string(&mut text)? > 65536 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(text)
}
fn available(yes: bool) -> &'static str {
    if yes { "available" } else { "unavailable" }
}
fn executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}
fn resolve(program: &Path) -> Option<PathBuf> {
    if program.is_absolute() {
        return executable(program).then(|| program.into());
    }
    if program.components().count() != 1 {
        return None;
    }
    env::split_paths(&env::var_os("PATH")?)
        .filter(|p| p.is_absolute())
        .map(|dir| dir.join(program))
        .find(|p| executable(p))
}
fn handler(path: Option<PathBuf>, name: &str) -> &'static str {
    let Some(path) = path.filter(|p| !p.as_os_str().is_empty()) else {
        return "unset";
    };
    let Some(actual) = resolve(&path) else {
        return "unavailable";
    };
    if actual.file_name().is_some_and(|f| f == name) {
        "configured"
    } else {
        "other"
    }
}
fn integrations() -> Report {
    let mut checks = Report::new();
    let git = credentials::git();
    checks.insert("git.signing", git.signing);
    checks.insert("git.signing.scope", git.scope);
    checks.insert("git.askpass", git.askpass);
    checks.insert("git.broker", credentials::broker("git"));
    checks.insert("gpg.pinentry", credentials::pinentry());
    checks.insert("gpg.broker", credentials::broker("gpg"));
    checks.insert("sudo.ai.broker", credentials::broker("sudo"));
    checks.insert("sudo.broker", credentials::broker("sudo-input"));
    checks.insert("ssh.broker", credentials::broker("ssh"));
    checks.insert(
        "sudo.askpass",
        handler(
            env::var_os("SUDO_ASKPASS").map(PathBuf::from),
            "keyveil-sudo-askpass",
        ),
    );
    let ssh = handler(
        env::var_os("SSH_ASKPASS").map(PathBuf::from),
        "keyveil-ssh-askpass",
    );
    checks.insert(
        "ssh.askpass",
        match ssh {
            _ if env::var("SSH_ASKPASS_REQUIRE").as_deref() == Ok("never") => "disabled",
            "configured" => "unmanaged",
            other => other,
        },
    );
    checks
}
fn fonts() -> &'static str {
    let mut count = 0;
    for path in ["KEYVEIL_FONT", "KEYVEIL_CODE_FONT"]
        .into_iter()
        .filter_map(env::var_os)
    {
        if !keyveil_core::host::open_regular(path)
            .and_then(|f| f.metadata())
            .is_ok_and(|m| m.len() > 0)
        {
            return "unavailable";
        }
        count += 1;
    }
    if count == 2 { "available" } else { "system" }
}

fn inspect(checks: &mut Report) -> bool {
    checks.insert("fonts", fonts());
    let user_manager = Program::Systemctl
        .bounded(std::time::Duration::from_secs(1))
        .args(["--user", "--no-pager", "show", "--property=Version"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    checks.insert("systemd.user", available(user_manager));
    let config = Config::load();
    checks.insert("config", available(config.is_ok()));
    checks.insert(
        "touch.waiting_file",
        match &config {
            Err(_) => "unknown",
            Ok(c) => c
                .touch
                .waiting_file
                .as_deref()
                .map_or("unset", |path| available(WaitingFile::watch(path).is_ok())),
        },
    );
    let status = keyveil_daemon::socket_path()
        .and_then(|path| StatusClient::connect(&path, false)?.read())
        .ok();
    checks.insert(
        "daemon",
        match status {
            Some(s) if s.state == State::Locked => "locked",
            Some(_) => "available",
            None => "unavailable",
        },
    );
    checks.insert(
        "logind",
        match keyveil_daemon::logind::session_active() {
            Some(true) => "available",
            Some(false) => "locked_or_inactive",
            None => "unavailable",
        },
    );
    checks.insert(
        "compositor.config",
        match monitors::configured_compositor() {
            Ok(name) => name,
            Err(e) if e.kind() == io::ErrorKind::InvalidInput => "ambiguous",
            Err(e) if e.kind() == io::ErrorKind::NotFound => "unset",
            Err(_) => "invalid",
        },
    );
    let protocols = monitors::capabilities();
    checks.insert(
        "wayland.layer_shell",
        available(protocols.as_ref().is_ok_and(|p| p.layer_shell)),
    );
    checks.insert(
        "wayland.presentation",
        available(protocols.is_ok_and(|p| p.presentation)),
    );
    checks.insert(
        "yubico.usb",
        match usb::yubikey::connected_count() {
            Ok(0) => "absent",
            Ok(_) => "present",
            Err(_) => "unknown",
        },
    );
    for (name, var, program) in [
        ("ssh", "KEYVEIL_SSH_PROGRAM", "ssh"),
        ("gpg", "KEYVEIL_GPG_PROGRAM", "gpg"),
    ] {
        let path = env::var_os(var).unwrap_or_else(|| program.into());
        checks.insert(name, available(resolve(Path::new(&path)).is_some()));
    }
    checks.insert("git", available(executable(Program::Git.path())));
    checks.insert(
        "cgroup.v2",
        available(Path::new("/sys/fs/cgroup/cgroup.controllers").is_file()),
    );
    for (name, program) in [
        ("systemd-run", Program::SystemdRun),
        ("systemctl", Program::Systemctl),
        ("sudo", Program::Sudo),
        ("sudo.ai.askpass", Program::AiAskpass),
        ("timeout", Program::Timeout),
        ("journalctl", Program::Journalctl),
    ] {
        checks.insert(name, available(executable(program.path())));
    }
    checks.insert("pam.u2f", pam::u2f(Path::new("/etc/pam.d")));
    checks["fonts"] != "unavailable"
        && ["config", "daemon", "logind", "wayland.layer_shell"]
            .iter()
            .all(|name| checks[name] == "available")
}
pub fn run(cmd: &str, args: &[String]) -> io::Result<u8> {
    if !args.is_empty() && args != ["--json"] {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut checks = integrations();
    let ready = cmd == "integrations" || inspect(&mut checks);
    let mut out = io::stdout().lock();
    if args.is_empty() {
        for (name, state) in checks {
            writeln!(out, "{name:<25} {state}")?;
        }
    } else {
        serde_json::to_writer(&mut out, &checks)?;
        writeln!(out)?;
    }
    Ok(u8::from(!ready))
}
