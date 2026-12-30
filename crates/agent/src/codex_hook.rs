//! Short-lived Codex Bash selections. Neither the command nor raw IDs enter the cache.
use crate::options::public_model;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, TryLockError},
    io::{Read, Seek, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

const MAX_CALLS: usize = 128;
const MAX_BYTES: u64 = 32 * 1024;
const MAX_AGE: u64 = 600;

#[derive(Deserialize)]
struct Call<'a> {
    session_id: &'a str,
    agent_id: Option<&'a str>,
    tool_use_id: &'a str,
    model: Option<&'a str>,
}

#[derive(Deserialize, Serialize)]
struct Selection {
    key: String,
    model: String,
    timestamp: u64,
}

fn key(session: &str, thread: &str, call: &str) -> Option<String> {
    let mut digest = Sha256::new();
    for id in [session, thread, call] {
        if id.trim().is_empty() || id.len() > 4096 {
            return None;
        }
        digest.update((id.len() as u64).to_be_bytes());
        digest.update(id);
    }
    Some(format!("{:x}", digest.finalize()))
}

// Serialize updates from concurrent hooks. A busy or unsafe cache is just a missing hint.
fn cache(write: bool) -> Option<(File, Vec<Selection>, u64)> {
    let root = PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?);
    let uid = rustix::process::geteuid().as_raw();
    if !root.is_absolute() {
        return None;
    }
    let dir = fs::symlink_metadata(&root).ok()?;
    if !dir.is_dir() || dir.uid() != uid || dir.mode() & 0o077 != 0 {
        return None;
    }
    let mut file = File::options()
        .read(true)
        .write(write)
        .create(write)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(root.join("keyveil-codex-models.json"))
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.uid() != uid || meta.nlink() != 1 || meta.mode() & 0o077 != 0 {
        return None;
    }
    for attempt in 0..=10 {
        match file.try_lock() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) if attempt < 10 => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(_) => return None,
        }
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let mut bytes = Zeroizing::new(Vec::new());
    (&mut file)
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let mut calls: Vec<Selection> = serde_json::from_slice(&bytes).unwrap_or_default();
    calls.retain(|entry| {
        now.checked_sub(entry.timestamp)
            .is_some_and(|age| age <= MAX_AGE)
            && entry.key.len() == 64
            && entry.key.bytes().all(|b| b.is_ascii_hexdigit())
            && public_model("codex", &entry.model)
    });
    Some((file, calls, now))
}

pub(super) fn record(input: &[u8]) -> Option<()> {
    let call: Call<'_> = serde_json::from_slice(input).ok()?;
    // A spawned agent shares the session with its parent, but has its own thread.
    let key = key(
        call.session_id,
        call.agent_id.unwrap_or(call.session_id),
        call.tool_use_id,
    )?;
    let (mut file, mut calls, timestamp) = cache(true)?;
    calls.retain(|entry| entry.key != key);
    if let Some(model) = call.model.filter(|m| public_model("codex", m)) {
        calls.insert(
            0,
            Selection {
                key,
                model: model.into(),
                timestamp,
            },
        );
    }
    calls.truncate(MAX_CALLS);
    let data = serde_json::to_vec(&calls).ok()?;
    file.rewind().ok()?;
    file.set_len(0).ok()?;
    file.write_all(&data).ok()
}

pub(super) fn selection() -> Option<String> {
    let key = key(
        &env::var("CODEX_SESSION_ID").ok()?,
        &env::var("CODEX_THREAD_ID").ok()?,
        &env::var("CODEX_TOOL_CALL_ID").ok()?,
    )?;
    let (_, calls, _) = cache(false)?;
    calls
        .into_iter()
        .find(|entry| entry.key == key)
        .map(|entry| entry.model)
}
