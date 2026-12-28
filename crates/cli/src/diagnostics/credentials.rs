//! Read the effective Git override in the calling repository. Never execute the configured helper.
use super::{Program, handler, read_config};
use std::{
    env,
    ffi::OsStr,
    io::{self, Read},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    process::Stdio,
};

fn git_settings() -> Option<Vec<u8>> {
    let mut command = Program::Git.bounded(std::time::Duration::from_secs(1));
    // Git's diagnostics may otherwise append to files or send events to sockets.
    for (key, _) in env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"GIT_TRACE") {
            command.env_remove(key);
        }
    }
    for key in ["GIT_TRACE2", "GIT_TRACE2_EVENT", "GIT_TRACE2_PERF"] {
        command.env(key, "0");
    }
    let mut child = command
        .args([
            "--no-pager",
            "config",
            "--null",
            "--show-scope",
            "--get-regexp",
            r"^(gpg\.(format|program|openpgp\.program|ssh\.program)|core\.askpass)$",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let mut bytes = Vec::new();
    let read = child.stdout.take()?.take(65537).read_to_end(&mut bytes);
    let status = child.wait().ok()?;
    if read.ok()? > 65536 || !matches!(status.code(), Some(0 | 1)) {
        return None;
    }
    Some(bytes)
}

pub(super) struct Git {
    pub signing: &'static str,
    pub scope: &'static str,
    pub askpass: &'static str,
}

pub(super) fn git() -> Git {
    let explicit = env::var_os("GIT_ASKPASS").map(PathBuf::from);
    let askpass = |path: PathBuf| {
        if path.as_os_str().is_empty() {
            "disabled"
        } else {
            match handler(Some(path), "keyveil-git-askpass") {
                "configured" => "unmanaged",
                status => status,
            }
        }
    };
    let unknown = Git {
        signing: "unknown",
        scope: "unknown",
        askpass: explicit.clone().map_or("unknown", askpass),
    };
    let Some(bytes) = git_settings() else {
        return unknown;
    };
    // Git accepts both program names for OpenPGP. The last assignment wins.
    let mut format = b"openpgp".as_slice();
    let mut format_scope = "unset";
    let mut openpgp = (None, "unset");
    let mut ssh = (None, "unset");
    let mut core_askpass = None;
    let mut fields = bytes.split(|&b| b == 0).filter(|s| !s.is_empty());
    while let Some(origin) = fields.next() {
        let scope = match origin {
            b"system" => "system",
            b"global" => "global",
            b"local" => "local",
            b"worktree" => "worktree",
            b"command" => "command",
            _ => return unknown,
        };
        let Some(item) = fields.next() else {
            return unknown;
        };
        let Some(i) = item.iter().position(|&b| b == b'\n') else {
            return unknown;
        };
        let value = &item[i + 1..];
        match &item[..i] {
            b"gpg.format" => {
                format = value;
                format_scope = scope;
            }
            b"gpg.program" | b"gpg.openpgp.program" => {
                openpgp = (Some(PathBuf::from(OsStr::from_bytes(value))), scope);
            }
            b"gpg.ssh.program" => {
                ssh = (Some(PathBuf::from(OsStr::from_bytes(value))), scope);
            }
            b"core.askpass" => core_askpass = Some(PathBuf::from(OsStr::from_bytes(value))),
            _ => return unknown,
        }
    }
    let (signing, scope) = match format {
        b"openpgp" => (handler(openpgp.0, "keyveil-gpg"), openpgp.1),
        b"ssh" => (handler(ssh.0, "keyveil-ssh-keygen"), ssh.1),
        _ => ("other", format_scope),
    };
    let prompt = explicit
        .or(core_askpass)
        .or_else(|| env::var_os("SSH_ASKPASS").map(PathBuf::from));
    Git {
        signing,
        scope,
        askpass: prompt.map_or("unset", askpass),
    }
}

pub(super) fn pinentry() -> &'static str {
    let home = env::var_os("GNUPGHOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".gnupg")));
    let Some(dir) = home.filter(|d| d.is_absolute()) else {
        return "unknown";
    };
    let config = match read_config(&dir.join("gpg-agent.conf")) {
        Ok(c) => c,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return "unset",
        _ => return "unknown",
    };
    let path = config
        .lines()
        .filter_map(|line| {
            let (key, value) = line.trim().split_once(char::is_whitespace)?;
            (key == "pinentry-program").then(|| PathBuf::from(value.trim()))
        })
        .next_back();
    match handler(path, "keyveil-pinentry") {
        "configured" => "unmanaged",
        status => status,
    }
}

/// Inventory only. Never connect to a socket or claim the remote UI is ready.
pub(super) fn broker(role: &str) -> &'static str {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let uid = rustix::process::geteuid().as_raw();
    if uid != 0
        && std::fs::symlink_metadata(format!("/run/keyveil-{role}-{uid}.sock"))
            .is_ok_and(|m| m.file_type().is_socket() && m.uid() == uid && m.mode() & 0o777 == 0o600)
    {
        "socket"
    } else {
        "unavailable"
    }
}
