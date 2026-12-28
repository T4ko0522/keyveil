//! Private pre-receive hook in the operation's bare repository. Push the
//! quarantined objects before the desktop Git is told the update succeeded.
use keyveil_core::host::Program;
use keyveil_credentials::managed::{DENIED, Role, git};
use std::{
    env,
    ffi::OsStr,
    io::{self, Read},
    os::unix::ffi::OsStrExt,
    process::{Command, ExitCode, Stdio},
};

struct Update<'a> {
    old: &'a [u8],
    new: &'a [u8],
    name: &'a [u8],
}

// Git refnames are byte strings. Apply check-ref-format to full branch
// and tag refs without starting a separate Git process for every update.
fn publishable(name: &[u8]) -> bool {
    (name.starts_with(b"refs/heads/") || name.starts_with(b"refs/tags/"))
        && !name.ends_with(b".")
        && !name
            .split(|&b| b == b'/')
            .any(|s| s.is_empty() || s.starts_with(b".") || s.ends_with(b".lock"))
        && !name.windows(2).any(|pair| pair == b".." || pair == b"@{")
        && !name
            .iter()
            .any(|b| b.is_ascii_control() || b" ~^:?*[\\".contains(b))
}

fn update(line: &[u8]) -> io::Result<Update<'_>> {
    let mut fields = line.split(|&b| b == b' ');
    let mut next = || fields.next().ok_or(DENIED);
    let (old, new, name) = (next()?, next()?, next()?);
    if fields.next().is_some()
        || !matches!(old.len(), 40 | 64)
        || old.len() != new.len()
        || !old.iter().chain(new).all(u8::is_ascii_hexdigit)
        || !publishable(name)
    {
        return Err(DENIED.into());
    }
    let empty = |id: &[u8]| id.iter().all(|&b| b == b'0');
    Ok(Update {
        old: if empty(old) { b"" } else { old },
        new: if empty(new) { b"" } else { new },
        name,
    })
}

fn run() -> io::Result<bool> {
    Role::Git.require_owner()?;
    let url = env::var(git::REPOSITORY).map_err(|_| DENIED)?;
    if !git::repository(&url) || !env::current_dir()?.starts_with(Role::Git.directory()) {
        return Err(DENIED.into());
    }
    let mut lines = Vec::new();
    io::stdin().take(65537).read_to_end(&mut lines)?;
    Ok(push_command(&url, &lines)?
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?
        .success())
}

fn push_command(url: &str, lines: &[u8]) -> io::Result<Command> {
    if lines.len() > 65536 {
        return Err(DENIED.into());
    }
    let updates = lines
        .strip_suffix(b"\n")
        .ok_or(DENIED)?
        .split(|&b| b == b'\n')
        .map(update)
        .collect::<io::Result<Vec<_>>>()?;
    // Inherit the trusted operation's Git settings and quarantine paths.
    // Never forward server diagnostics, helper output or a desktop refspec.
    let mut push = Command::new(Program::Git.path());
    push.args(["push", "--quiet", "--no-verify"]);
    if updates.len() > 1 {
        push.arg("--atomic");
    }
    for u in &updates {
        push.arg(OsStr::from_bytes(
            &[b"--force-with-lease=", u.name, b":", u.old].concat(),
        ));
    }
    push.arg("--").arg(url);
    for u in updates {
        push.arg(OsStr::from_bytes(&[u.new, b":", u.name].concat()));
    }
    Ok(push)
}

fn main() -> ExitCode {
    if run().unwrap_or(false) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[test]
fn accepts_literal_git_branch_and_tag_names() {
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    for name in [
        "refs/heads/feature@work",
        "refs/heads/機能",
        "refs/tags/公開@v1",
    ] {
        let line = format!("{a} {b} {name}");
        assert_eq!(update(line.as_bytes()).unwrap().name, name.as_bytes());
    }
}

#[test]
fn preserves_non_utf8_refs_in_lease_and_destination() {
    let old = "0".repeat(40);
    let new = "b".repeat(40);
    let name = b"refs/tags/\xff";
    let line = [format!("{old} {new} ").as_bytes(), name, b"\n"].concat();
    let push = push_command("https://example.invalid/repo", &line).unwrap();
    let args: Vec<_> = push.get_args().map(|arg| arg.as_bytes()).collect();
    assert!(args.contains(&b"--force-with-lease=refs/tags/\xff:".as_slice()));
    assert_eq!(args.last().unwrap(), &[new.as_bytes(), b":", name].concat());
}

#[test]
fn only_literal_ref_transactions_are_forwarded() {
    let (a, b) = ("a".repeat(40), "0".repeat(40));
    let deletion = format!("{a} {b} refs/heads/main");
    assert_eq!(update(deletion.as_bytes()).unwrap().new, b"");
    assert_eq!(
        update(format!("{b} {a} refs/tags/v1").as_bytes())
            .unwrap()
            .old,
        b""
    );
    for name in [
        "HEAD",
        "refs/heads/a:b",
        "refs/remotes/other",
        "refs/heads/main --all",
        "refs/heads/a..b",
        "refs/heads/main@{1}",
        "refs/heads/topic.lock/sub",
        "refs/heads/end.",
        "refs/tags//sub",
        "refs/tags/a~",
        "refs/heads/a^",
        "refs/heads/a?",
        "refs/tags/a[bc]",
        "refs/heads/a\\b",
        "refs/heads/a\x7f",
        "refs/heads/a\tb",
        "refs/tags/*",
        "refs/heads/../other",
    ] {
        assert!(update(format!("{a} {b} {name}").as_bytes()).is_err());
    }
    assert!(update(b"one two refs/heads/main").is_err());
}
