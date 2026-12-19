//! Isolated measurements, with no logind session or user configuration inherited.
use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> io::Result<Self> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("keyveil-measure-{}-{nonce}", std::process::id()));
        fs::DirBuilder::new().create(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
        Ok(Self(path))
    }
    fn command(&self, binary: &Path) -> Command {
        let mut command = Command::new(binary);
        command
            .env_clear()
            .env("HOME", &self.0)
            .env("XDG_RUNTIME_DIR", &self.0)
            .env("XDG_CONFIG_HOME", &self.0)
            .env("XDG_STATE_HOME", &self.0)
            .env("XDG_CACHE_HOME", &self.0)
            .env("PATH", "")
            .current_dir(&self.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn ticks_from_stat(stat: &str) -> io::Result<u64> {
    let fields = stat
        .rsplit_once(')')
        .ok_or(io::ErrorKind::InvalidData)?
        .1
        .split_whitespace()
        .collect::<Vec<_>>();
    let parse = |index: usize| -> io::Result<u64> {
        fields
            .get(index)
            .ok_or(io::ErrorKind::InvalidData)?
            .parse()
            .map_err(|_| io::ErrorKind::InvalidData.into())
    };
    Ok(parse(11)? + parse(12)?)
}
fn ticks(pid: u32) -> io::Result<u64> {
    ticks_from_stat(&fs::read_to_string(format!("/proc/{pid}/stat"))?)
}
fn rss_kib(pid: u32) -> io::Result<u64> {
    let status = fs::read_to_string(format!("/proc/{pid}/status"))?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|value| value.split_whitespace().next())
        .ok_or(io::ErrorKind::InvalidData)?
        .parse()
        .map_err(|_| io::ErrorKind::InvalidData.into())
}
fn daemon(binary: &Path, run: u32) -> io::Result<()> {
    let scratch = Scratch::new()?;
    let started = Instant::now();
    let mut child = Process(scratch.command(binary).spawn()?);
    let pid = child.0.id();
    let socket = scratch.0.join("keyveil/daemon.sock");
    while !socket.exists() {
        if let Some(status) = child.0.try_wait()? {
            return Err(io::Error::other(format!(
                "daemon exited before ready: {status}"
            )));
        }
        if started.elapsed() > Duration::from_secs(5) {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "daemon readiness"));
        }
        thread::sleep(Duration::from_millis(1));
    }
    let ready_us = started.elapsed().as_micros();
    let before = ticks(pid)?;
    let idle = Instant::now();
    thread::sleep(Duration::from_secs(2));
    let idle_ms = idle.elapsed().as_millis();
    let delta = ticks(pid)?.saturating_sub(before);
    let rss = rss_kib(pid)?;
    child.0.kill()?;
    let status = child.0.wait()?;
    let absent = !Path::new(&format!("/proc/{pid}")).exists();
    println!(
        "daemon run={run} ready_us={ready_us} idle_ms={idle_ms} cpu_ticks={delta} rss_kib={rss} status={status} proc_absent={absent}"
    );
    if !absent {
        return Err(io::Error::other("daemon process remains"));
    }
    Ok(())
}
fn preview(binary: &Path, run: u32) -> io::Result<()> {
    let scratch = Scratch::new()?;
    let image = scratch.0.join("agent.png");
    let started = Instant::now();
    let mut child = Process(
        scratch
            .command(binary)
            .args(["--scene", "agent", "--snap"])
            .arg(&image)
            .spawn()?,
    );
    let pid = child.0.id();
    let mut peak = 0;
    let status = loop {
        if let Ok(rss) = rss_kib(pid) {
            peak = peak.max(rss);
        }
        if let Some(status) = child.0.try_wait()? {
            break status;
        }
        if started.elapsed() > Duration::from_secs(30) {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "preview render"));
        }
        thread::sleep(Duration::from_millis(1));
    };
    let absent = !Path::new(&format!("/proc/{pid}")).exists();
    let bytes = fs::metadata(&image).map(|m| m.len()).unwrap_or(0);
    println!(
        "preview run={run} elapsed_us={} sampled_peak_rss_kib={peak} status={status} snapshot_bytes={bytes} proc_absent={absent}",
        started.elapsed().as_micros()
    );
    if !status.success() || bytes == 0 || !absent {
        return Err(io::Error::other("preview render failed"));
    }
    Ok(())
}
fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let daemon_path = fs::canonicalize(args.next().ok_or_else(|| {
        io::Error::other("usage: measure /absolute/keyveild [/absolute/keyveil-preview]")
    })?)?;
    let preview_path = args.next().map(fs::canonicalize).transpose()?;
    if args.next().is_some() {
        return Err(io::Error::other("unexpected argument"));
    }
    for run in 1..=3 {
        daemon(&daemon_path, run)?;
    }
    if let Some(path) = preview_path {
        for run in 1..=3 {
            preview(&path, run)?;
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_cpu_ticks_after_parenthesized_process_name() {
        assert_eq!(
            ticks_from_stat("1 (weird ) name) S 0 0 0 0 0 0 0 0 0 0 17 23").unwrap(),
            40
        );
        assert!(ticks_from_stat("broken").is_err());
    }
}
