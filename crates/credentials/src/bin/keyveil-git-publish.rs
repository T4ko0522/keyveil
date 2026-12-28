//! Private pre-receive hook in the operation's bare repository. Push the
//! quarantined objects before the desktop Git is told the update succeeded.
use keyveil_core::host::Program;
use keyveil_credentials::managed::{DENIED, Role, git};
use std::{
    env,
    io::{self, Read},
    process::{Command, ExitCode, Stdio},
};

struct Update<'a> {
    old: &'a str,
    new: &'a str,
    name: &'a str,
}

fn update(line: &str) -> io::Result<Update<'_>> {
    let mut fields = line.split(' ');
    let mut next = || fields.next().ok_or(DENIED);
    let (old, new, name) = (next()?, next()?, next()?);
    if fields.next().is_some()
        || !matches!(old.len(), 40 | 64)
        || old.len() != new.len()
        || !old
            .bytes()
            .chain(new.bytes())
            .all(|b| b.is_ascii_hexdigit())
        || !(name.starts_with("refs/heads/") || name.starts_with("refs/tags/"))
        || name
            .split('/')
            .any(|s| s.is_empty() || s.starts_with('.') || s.ends_with(".lock"))
        || name.contains("..")
        || name.ends_with('.')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_+-.".contains(&b))
    {
        return Err(DENIED.into());
    }
    let empty = |id: &str| id.bytes().all(|b| b == b'0');
    Ok(Update {
        old: if empty(old) { "" } else { old },
        new: if empty(new) { "" } else { new },
        name,
    })
}

fn run() -> io::Result<bool> {
    Role::Git.require_owner()?;
    let url = env::var(git::REPOSITORY).map_err(|_| DENIED)?;
    if !git::repository(&url) || !env::current_dir()?.starts_with(Role::Git.directory()) {
        return Err(DENIED.into());
    }
    let mut lines = String::new();
    io::stdin().take(65537).read_to_string(&mut lines)?;
    if lines.len() > 65536 || !lines.ends_with('\n') {
        return Err(DENIED.into());
    }
    let updates = lines.lines().map(update).collect::<io::Result<Vec<_>>>()?;
    // Inherit the trusted operation's Git settings and quarantine paths.
    // Never forward server diagnostics, helper output or a desktop refspec.
    let mut push = Command::new(Program::Git.path());
    push.args(["push", "--quiet", "--no-verify"]);
    if updates.len() > 1 {
        push.arg("--atomic");
    }
    for u in &updates {
        push.arg(format!("--force-with-lease={}:{}", u.name, u.old));
    }
    push.arg("--").arg(url);
    for u in updates {
        push.arg(format!("{}:{}", u.new, u.name));
    }
    Ok(push
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?
        .success())
}

fn main() -> ExitCode {
    if run().unwrap_or(false) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[test]
fn only_literal_ref_transactions_are_forwarded() {
    let (a, b) = ("a".repeat(40), "0".repeat(40));
    let deletion = format!("{a} {b} refs/heads/main");
    assert_eq!(update(&deletion).unwrap().new, "");
    assert_eq!(update(&format!("{b} {a} refs/tags/v1")).unwrap().old, "");
    for name in [
        "HEAD",
        "refs/heads/a:b",
        "refs/remotes/other",
        "refs/heads/main --all",
        "refs/heads/a..b",
        "refs/tags/*",
        "refs/heads/../other",
    ] {
        assert!(update(&format!("{a} {b} {name}")).is_err());
    }
    assert!(update("one two refs/heads/main").is_err());
}
