//! One bounded JSONL file. A separate lock remains stable across atomic replacements.
mod stats;
use keyveil_agent::{Identity, Invocation};
use keyveil_core::{Audit, Outcome};
use rustix::{fs::OFlags, process::geteuid};
use serde::{Deserialize, Serialize};
pub use stats::*;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::PathBuf,
};

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub id: String,
    pub timestamp: u64,
    #[serde(rename = "type")]
    pub kind: String,
    pub executable: PathBuf,
    pub identity: Identity,
    pub use_auth_cache: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    arguments: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cwd: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    impact: Option<String>,
    pub event: Observation,
}
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(tag = "stage", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Observation {
    Received,
    Finished {
        result: Outcome,
        elapsed_ms: u64,
        exit_code: Option<i32>,
        reason: Option<Reason>,
    },
}
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    User,
    Deadline,
    LeaseLost,
    Unavailable,
    Rejected,
    AuthenticationRejected,
    Unverified,
}
impl Record {
    pub fn received(
        id: &str,
        timestamp: u64,
        inv: &Invocation,
        identity: Identity,
        use_auth_cache: bool,
    ) -> Self {
        Self {
            id: id.into(),
            timestamp,
            kind: "agent-sudo".into(),
            executable: inv.executable.clone(),
            identity,
            use_auth_cache,
            arguments: Some(inv.arguments.clone()),
            cwd: Some(inv.cwd.clone()),
            impact: Some(inv.impact.clone()),
            event: Observation::Received,
        }
    }
    fn restrict(&mut self, p: &Audit) {
        if !p.include_arguments {
            self.arguments = None
        }
        if !p.include_cwd {
            self.cwd = None
        }
        if !p.include_impact {
            self.impact = None
        }
    }
}
pub struct History {
    dir: PathBuf,
    policy: Audit,
}
impl History {
    pub fn new(dir: PathBuf, policy: Audit) -> Self {
        Self { dir, policy }
    }
    fn open(&self, name: &str, create: bool) -> io::Result<File> {
        let f = OpenOptions::new()
            .create(create)
            .read(true)
            .write(create)
            .mode(0o600)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
            .open(self.dir.join(name))?;
        let m = f.metadata()?;
        if !m.is_file()
            || m.nlink() != 1
            || m.uid() != geteuid().as_raw()
            || m.mode() & 0o777 != 0o600
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(f)
    }
    pub fn record(&self, row: Record) -> io::Result<()> {
        if self.policy.enabled {
            self.update(row.timestamp, Some(row))?;
        }
        Ok(())
    }
    pub fn read(&self, now: u64) -> io::Result<Vec<Record>> {
        if !self.dir.try_exists()? {
            return Ok(Vec::new());
        }
        self.update(now, None)
    }
    fn update(&self, now: u64, new: Option<Record>) -> io::Result<Vec<Record>> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        let m = fs::symlink_metadata(&self.dir)?;
        if !m.is_dir() || m.mode() & 0o777 != 0o700 || m.uid() != geteuid().as_raw() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let lock = self.open("audit.lock", true)?;
        lock.lock()?;
        let mut rows = Vec::new();
        match self.open("audit.jsonl", false) {
            Ok(file) => {
                for line in BufReader::new(file).lines() {
                    let line = line?;
                    if let Ok(row) = serde_json::from_str::<Record>(&line) {
                        rows.push(row)
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        rows.extend(new);
        let age = u64::from(self.policy.retention_days) * 86400;
        rows.retain(|r| now.saturating_sub(r.timestamp) < age);
        rows.sort_by_key(|r| r.timestamp);
        let mut remaining = u64::from(self.policy.max_size_mb) * 1_000_000;
        let mut lines = Vec::new();
        for row in rows.iter_mut().rev() {
            row.restrict(&self.policy);
            let mut line = serde_json::to_vec(row)?;
            line.push(b'\n');
            let Some(left) = remaining.checked_sub(line.len() as u64) else {
                break;
            };
            remaining = left;
            lines.push(line);
        }
        rows.drain(..rows.len() - lines.len());
        replace(&self.dir.join("audit.jsonl"), |file| {
            lines.iter().rev().try_for_each(|line| file.write_all(line))
        })?;
        Ok(rows)
    }
}

fn replace(
    dest: &std::path::Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let mut tmp =
        tempfile::NamedTempFile::new_in(dest.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    write(tmp.as_file_mut())?;
    tmp.as_file().sync_all()?;
    tmp.persist(dest).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_space_does_not_replace_the_previous_history() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("audit.jsonl");
        fs::write(&dest, b"previous").unwrap();
        let err = replace(&dest, |f| {
            f.write_all(b"partial")?;
            Err(io::ErrorKind::StorageFull.into())
        })
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::StorageFull);
        assert_eq!(fs::read(&dest).unwrap(), b"previous");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }
}
