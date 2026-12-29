//! Only the explicit install and uninstall subcommands cross this boundary.
use crate::{Config, PROXY, config::Display, plan::Plan, units::Account};
use keyveil_core::executable::{open_config, pin};
use std::{
    env,
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
};

fn command(name: &str) -> Command {
    let mut cmd = Command::new(format!("/usr/bin/{name}"));
    cmd.env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .current_dir("/");
    cmd
}

fn run(name: &str, args: &[&str]) -> io::Result<()> {
    let status = command(name).args(args).status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "{name} {} failed ({status})",
            args.join(" ")
        )));
    }
    Ok(())
}

pub fn require_root() -> io::Result<File> {
    let denied = || {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "run as root from a verified, root-managed AppImage",
        )
    };
    let image = env::var_os("KEYVEIL_APPIMAGE").ok_or_else(denied)?;
    // SAFETY: these calls only read the process credentials.
    if unsafe { libc::getuid() != 0 || libc::geteuid() != 0 } {
        return Err(denied());
    }
    pin(Path::new(&image)).map_err(|_| denied())?;
    pin(&env::current_exe()?).map_err(|_| denied())?;
    if fs::read_to_string("/proc/1/comm")?.trim() != "systemd"
        || !Path::new("/run/systemd/system").is_dir()
    {
        return Err(io::Error::other("requires systemd as PID 1"));
    }
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .mode(0o600)
        .open("/run/keyveil-services.lock")?;
    lock.try_lock().map_err(io::Error::other)?;
    Ok(lock)
}

pub fn payload(path: &str) -> io::Result<File> {
    let exe = env::current_exe()?;
    let usr = exe
        .parent()
        .and_then(Path::parent)
        .ok_or(io::ErrorKind::InvalidData)?;
    let source = usr.join(
        path.strip_prefix(crate::plan::BASE)
            .ok_or(io::ErrorKind::InvalidInput)?,
    );
    open_config(&source)
        .map_err(|e| io::Error::other(format!("AppImage payload {}: {e}", source.display())))
}

pub fn proxy() -> &'static str {
    if Path::new(PROXY).exists() {
        PROXY
    } else {
        "/lib/systemd/systemd-socket-proxyd"
    }
}

fn lookup(database: &str, name: &str) -> io::Result<Option<u32>> {
    let result = command("getent").args([database, name]).output()?;
    if result.status.code() == Some(2) {
        return Ok(None);
    }
    if result.status.success()
        && let Some(id) = std::str::from_utf8(&result.stdout)
            .ok()
            .and_then(|s| s.split(':').nth(2))
            .and_then(|id| id.parse().ok())
    {
        return Ok(Some(id));
    }
    Err(io::Error::other(format!(
        "cannot resolve {database} {name}"
    )))
}

pub fn preflight(config: &Config, plan: &Plan) -> io::Result<()> {
    let mut commands = vec![
        "/usr/bin/systemctl",
        "/usr/bin/systemd-sysusers",
        "/usr/bin/systemd-tmpfiles",
        "/usr/bin/getent",
    ];
    if let Display::User { user_compositor } = &config.display {
        commands.push(&user_compositor.executable);
    }
    if config.ai_sudo || config.sudo {
        commands.push("/usr/bin/sudo");
    }
    if config.ai_sudo {
        commands.push("/usr/bin/systemd-run");
    }
    if config.credentials() {
        commands.push(proxy());
    }
    if config.openpgp {
        commands.extend(["/usr/bin/gpg", "/usr/bin/gpg-agent"]);
    }
    if config.ssh.is_some() {
        commands.extend([
            "/usr/bin/ssh",
            "/usr/bin/ssh-add",
            "/usr/bin/ssh-agent",
            "/usr/bin/ssh-keygen",
            "/usr/bin/rm",
        ]);
    }
    if let Some(policy) = &config.git {
        commands.push("/usr/bin/git");
        open_config(Path::new(&policy.ca_file))
            .map_err(|e| io::Error::other(format!("ca_file: {e}")))?;
    }
    for path in commands {
        pin(Path::new(path)).map_err(|e| io::Error::other(format!("{path}: {e}")))?;
    }
    if lookup("passwd", &config.uid.to_string())? != Some(config.uid) {
        return Err(io::Error::other("unknown desktop uid"));
    }
    let existing = command("systemctl")
        .args(["list-unit-files", "--no-legend", "--no-pager", "keyveil-*"])
        .output()?;
    if !existing.status.success()
        || String::from_utf8_lossy(&existing.stdout)
            .lines()
            .filter_map(|line| line.split_ascii_whitespace().next())
            .any(|name| plan.units().any(|unit| unit == name))
    {
        return Err(io::Error::other(
            "cannot confirm that Keyveil system units are absent",
        ));
    }
    for (enabled, name) in [
        (config.sudo, "keyveil-sudo-source"),
        (config.ai_sudo, "keyveil-ai-sudo-source"),
    ] {
        if enabled && (lookup("passwd", name)?.is_some() || lookup("group", name)?.is_some()) {
            return Err(io::Error::other(format!(
                "{name} requires a dynamic system identity"
            )));
        }
    }
    accounts(plan, false, config.uid)
}

// Keep UID and GID ownership records after uninstall, together with the accounts
// and key stores. Never adopt an unrelated account with the same name.
fn accounts(plan: &Plan, created: bool, desktop: u32) -> io::Result<()> {
    for (name, kind) in &plan.accounts {
        let path = PathBuf::from("/var/lib/keyveil-services").join(name);
        let uid = if !matches!(kind, Account::Group) {
            lookup("passwd", name)?
        } else {
            None
        };
        let gid = lookup("group", name)?;
        let mut identity = format!("{}:{}", uid.unwrap_or_default(), gid.unwrap_or_default());
        if let Account::KeyStore { desktop_uid } = kind {
            identity.push_str(&format!(":{desktop_uid}"));
        }
        if gid == Some(0) || uid == Some(0) || uid == Some(desktop) {
            return Err(io::Error::other(format!(
                "invalid service identity: {name}"
            )));
        }
        if created {
            if gid.is_none() || (!matches!(kind, Account::Group) && uid.is_none()) {
                return Err(io::Error::other(format!(
                    "missing service identity: {name}"
                )));
            }
            if !path.try_exists()? {
                File::options()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&path)?
                    .write_all(identity.as_bytes())?;
            }
        } else if uid.is_none() && gid.is_none() && !path.try_exists()? {
            if Path::new("/var/lib").join(name).try_exists()?
                || Path::new("/run").join(name).try_exists()?
            {
                return Err(io::Error::other(format!(
                    "existing service directory: {name}"
                )));
            }
            continue;
        }
        let mut record = String::new();
        if open_config(&path)
            .and_then(|mut f| f.read_to_string(&mut record))
            .is_err()
            || identity != record
        {
            return Err(io::Error::other(format!(
                "service identity or desktop UID conflict: {name}"
            )));
        }
    }
    Ok(())
}

pub fn provision(plan: &Plan, uid: u32) -> io::Result<()> {
    run("systemd-sysusers", &["/etc/sysusers.d/keyveil.conf"])?;
    accounts(plan, true, uid)?;
    run(
        "systemd-tmpfiles",
        &["--create", "/etc/tmpfiles.d/keyveil.conf"],
    )
}

pub fn reload() -> io::Result<()> {
    run("systemctl", &["daemon-reload"])
}

pub fn start(plan: &Plan) -> io::Result<()> {
    reload()?;
    let mut args = vec!["start"];
    args.extend(plan.sockets());
    run("systemctl", &args)
}

pub fn stop(plan: &Plan) -> io::Result<()> {
    let names: Vec<_> = plan
        .units()
        .map(|unit| unit.replace("@.service", "@*.service"))
        .collect();
    let mut args = vec!["stop"];
    args.extend(names.iter().map(String::as_str));
    run("systemctl", &args)
}
