//! Optional Claude command hooks cache only the session's public model selection.
use crate::{Identity, Source, context::Context};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    hash::{Hash, Hasher},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

#[derive(Deserialize)]
struct Hook {
    session_id: String,
    hook_event_name: String,
    model: Option<String>,
    to_model: Option<String>,
}
#[derive(Deserialize, Serialize)]
struct Record {
    model: Option<String>,
}

fn start(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()
}
fn safe(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        m.is_dir() && m.uid() == rustix::process::geteuid().as_raw() && m.mode() & 0o077 == 0
    })
}
fn directory(root: &Path) -> Option<PathBuf> {
    if !root.is_absolute() || !safe(root) {
        return None;
    }
    let dir = root.join("keyveil-claude");
    match fs::create_dir(&dir) {
        Ok(()) => fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).ok()?,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return None,
    }
    safe(&dir).then_some(dir)
}
fn path(root: &Path, session: &str, pid: u32, ticks: u64) -> Option<PathBuf> {
    if session.is_empty() || session.len() > 4096 {
        return None;
    }
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    session.hash(&mut hash);
    Some(directory(root)?.join(format!("{pid}-{ticks}-{:016x}.json", hash.finish())))
}
fn handle(input: &str, root: &Path, pid: u32, ticks: u64) -> Option<()> {
    let input: Hook = serde_json::from_str(input).ok()?;
    let path = path(root, &input.session_id, pid, ticks)?;
    if input.hook_event_name == "SessionEnd"
        || (input.hook_event_name == "SessionStart" && input.model.is_none())
    {
        match fs::remove_file(path) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return None,
        }
        return Some(());
    }
    let model = match input.hook_event_name.as_str() {
        "SessionStart" => input.model,
        "PostModelSwitch" => input.to_model,
        _ => return None,
    }
    .filter(|model| crate::options::public_model("claude", model));
    let bytes = serde_json::to_vec(&Record { model }).ok()?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&temp)
        .ok()?;
    if file.write_all(&bytes).is_err() || fs::rename(&temp, &path).is_err() {
        let _ = fs::remove_file(temp);
        return None;
    }
    Some(())
}
fn nearest_claude() -> Option<u32> {
    for (pid, exe) in crate::ancestor_processes() {
        if let Some(name) = crate::harness_name(&exe) {
            return (name == "claude").then_some(pid);
        }
        if matches!(
            exe.file_name().and_then(|n| n.to_str()),
            Some("node" | "nodejs")
        ) {
            let mut bytes = Zeroizing::new(Vec::new());
            fs::File::open(format!("/proc/{pid}/cmdline"))
                .ok()?
                .take(65537)
                .read_to_end(&mut bytes)
                .ok()?;
            if bytes.len() > 65536 {
                return None;
            }
            let args = Zeroizing::new(
                bytes
                    .split(|b| *b == 0)
                    .skip(1)
                    .map(|v| String::from_utf8_lossy(v).into_owned())
                    .collect::<Vec<_>>(),
            );
            if let Some((name, _)) = crate::session(&exe, &args) {
                return (name == "claude").then_some(pid);
            }
        }
    }
    None
}
/// Hook failures are silent so optional display metadata never blocks the agent.
pub fn run() {
    let run = || -> Option<()> {
        let root = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
        let pid = nearest_claude()?;
        let ticks = start(pid)?;
        let mut input = Zeroizing::new(String::new());
        std::io::stdin()
            .take(65537)
            .read_to_string(&mut input)
            .ok()?;
        if input.len() > 65536 {
            return None;
        }
        handle(&input, &root, pid, ticks)
    };
    let _ = run();
}
pub(super) fn apply(id: &mut Identity, ctx: &Context<'_>) {
    if id.harness.value.as_deref() != Some("claude") || id.harness.source != Source::Detected {
        return;
    }
    let read = || -> Option<Record> {
        let pid = ctx.pid?;
        let ticks = start(pid)?;
        let session = ctx.get("CLAUDE_CODE_SESSION_ID")?;
        let root = PathBuf::from(ctx.get("XDG_RUNTIME_DIR")?);
        if !safe(&root.join("keyveil-claude")) {
            return None;
        }
        let path = path(&root, &session, pid, ticks)?;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file()
            || meta.uid() != rustix::process::geteuid().as_raw()
            || meta.mode() & 0o077 != 0
            || meta.len() > 4096
        {
            return None;
        }
        let mut data = Zeroizing::new(String::new());
        file.take(4097).read_to_string(&mut data).ok()?;
        if data.len() > 4096 {
            return None;
        }
        serde_json::from_str(&data).ok()
    };
    if let Some(record) = read() {
        let model = record
            .model
            .filter(|m| crate::options::public_model("claude", m));
        let inferred = model.is_some();
        id.model.value = model.or_else(|| id.model.claim.clone());
        id.model.source = if inferred {
            Source::Inferred
        } else if id.model.value.is_none() {
            Source::Unknown
        } else {
            Source::Declared
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_selection_is_inferred_and_unknown_selection_restores_claim() {
        let root = tempfile::tempdir().unwrap();
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let pid = std::process::id();
        let ticks = start(pid).unwrap();
        let lookup = |key: &str| match key {
            "XDG_RUNTIME_DIR" => Some(root.path().to_str().unwrap().into()),
            "CLAUDE_CODE_SESSION_ID" => Some("test-session".into()),
            _ => None,
        };
        let ctx = Context {
            pid: Some(pid),
            cwd: None,
            lookup: &lookup,
        };
        let mut id = crate::identify(&["claude".into()], None, None, Some("user-model"));
        handle(
            r#"{"session_id":"test-session","hook_event_name":"SessionStart","model":"sonnet"}"#,
            root.path(),
            pid,
            ticks,
        )
        .unwrap();
        apply(&mut id, &ctx);
        assert_eq!(id.model.value.as_deref(), Some("sonnet"));
        assert_eq!(id.model.source, Source::Inferred);
        assert_eq!(id.model.claim.as_deref(), Some("user-model"));
        handle(r#"{"session_id":"test-session","hook_event_name":"PostModelSwitch","to_model":"private"}"#,root.path(),pid,ticks).unwrap();
        apply(&mut id, &ctx);
        assert_eq!(id.model.value.as_deref(), Some("user-model"));
        assert_eq!(id.model.source, Source::Declared);
        assert!(!format!("{id:?}").contains("private"));
    }
    #[test]
    fn switch_replaces_and_end_removes_only_matching_identity() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
        let p = path(root, "private-session", 42, 7).unwrap();
        assert!(!p.to_str().unwrap().contains("private-session"));
        handle(
            r#"{"session_id":"private-session","hook_event_name":"SessionStart","model":"sonnet"}"#,
            root,
            42,
            7,
        )
        .unwrap();
        assert!(fs::read_to_string(&p).unwrap().contains("sonnet"));
        handle(r#"{"session_id":"private-session","hook_event_name":"PostModelSwitch","to_model":"opus"}"#,root,42,7).unwrap();
        assert!(fs::read_to_string(&p).unwrap().contains("opus"));
        handle(
            r#"{"session_id":"private-session","hook_event_name":"SessionStart"}"#,
            root,
            42,
            7,
        )
        .unwrap();
        assert!(!p.exists(), "a model-less start must allow launch settings");
        handle(r#"{"session_id":"private-session","hook_event_name":"PostModelSwitch","to_model":"private"}"#,root,42,7).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), r#"{"model":null}"#);
        handle(
            r#"{"session_id":"private-session","hook_event_name":"SessionEnd"}"#,
            root,
            42,
            8,
        )
        .unwrap();
        assert!(p.exists());
        handle(
            r#"{"session_id":"private-session","hook_event_name":"SessionEnd"}"#,
            root,
            42,
            7,
        )
        .unwrap();
        assert!(!p.exists());
    }
    #[test]
    fn unsafe_root_and_symlink_directory_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(path(root.path(), "x", 1, 1).is_none());
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
        std::os::unix::fs::symlink("/tmp", root.path().join("keyveil-claude")).unwrap();
        assert!(path(root.path(), "x", 1, 1).is_none());
    }
    #[test]
    fn no_hook_registration_does_not_create_runtime_files() {
        let root = tempfile::tempdir().unwrap();
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let lookup = |key: &str| match key {
            "XDG_RUNTIME_DIR" => Some(root.path().to_str().unwrap().into()),
            "CLAUDE_CODE_SESSION_ID" => Some("test".into()),
            _ => None,
        };
        let ctx = Context {
            pid: Some(std::process::id()),
            cwd: None,
            lookup: &lookup,
        };
        let mut id = crate::identify(&["claude".into()], None, None, None);
        apply(&mut id, &ctx);
        assert!(!root.path().join("keyveil-claude").exists());
    }
}
