//! Per-request transient service. No command is launched before the caller's display gate.
use keyveil_agent::Invocation;
use std::{
    fs, io,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

const RUN: &str = "/run/current-system/sw/bin/systemd-run";
const CTL: &str = "/run/current-system/sw/bin/systemctl";

pub struct Sudo {
    child: Child,
    unit: String,
    command: Vec<u8>,
    observed: bool,
    stopped: bool,
    pids: Option<std::path::PathBuf>,
    permit: std::path::PathBuf,
}

fn command_bytes(inv: &Invocation) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    let mut bytes = inv.executable.as_os_str().as_bytes().to_vec();
    bytes.push(0);
    for arg in &inv.arguments {
        bytes.extend_from_slice(arg.as_bytes());
        bytes.push(0);
    }
    bytes
}
fn matches_process(
    status: &str,
    cgroup: &str,
    cmdline: &[u8],
    unit: &str,
    expected: &[u8],
) -> bool {
    status
        .lines()
        .find(|s| s.starts_with("Uid:"))
        .and_then(|s| s.split_whitespace().nth(2))
        == Some("0")
        && cgroup.lines().any(|s| {
            s.split_once("::")
                .is_some_and(|(_, p)| p.rsplit('/').next() == Some(unit))
        })
        && cmdline == expected
}
fn arguments(inv: &Invocation, cache: bool, unit: &str, permit: &str) -> Vec<String> {
    let mut args = [
        "--user",
        "--quiet",
        "--collect",
        "--wait",
        "--pipe",
        "--service-type=exec",
        "--same-dir",
        "--expand-environment=no",
        "--description=Keyveil",
        "--property=RuntimeMaxSec=120s",
        "--property=TimeoutStopSec=2s",
        "--property=KillMode=control-group",
        "--setenv=SUDO_ASKPASS=/run/current-system/sw/bin/false",
    ]
    .map(str::to_owned)
    .to_vec();
    args.push(format!("--unit={unit}"));
    args.push(format!("--property=ConditionPathExists={permit}"));
    args.push(format!(
        "--property=ConditionPathExists=/proc/{}",
        std::process::id()
    ));
    args.extend(["--".into(), "/run/wrappers/bin/sudo".into()]);
    args.extend(inv.sudo_arguments(cache));
    args
}

impl Sudo {
    pub fn spawn(inv: &Invocation, cache: bool, id: &str) -> io::Result<Self> {
        if id.len() != 36
            || !id.bytes().enumerate().all(|(i, b)| {
                if [8, 13, 18, 23].contains(&i) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid request id",
            ));
        }
        let status = fs::read_to_string("/proc/self/status")?;
        if status
            .lines()
            .find(|s| s.starts_with("Uid:"))
            .and_then(|s| s.split_whitespace().nth(2))
            == Some("0")
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Keyveil must run as a regular user",
            ));
        }
        let unit = format!("keyveil-sudo-{id}.service");
        let root = std::env::var("XDG_RUNTIME_DIR").map_err(|_| io::ErrorKind::InvalidInput)?;
        let permit = format!("{root}/keyveil/{id}.permit");
        if !Path::new(&permit).is_file() || permit.contains(['%', '\n', '\r', '\\']) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let child = Command::new(RUN)
            .args(arguments(inv, cache, &unit, &permit))
            .current_dir(&inv.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()?;
        Ok(Self {
            child,
            unit,
            command: command_bytes(inv),
            observed: false,
            stopped: false,
            pids: None,
            permit: permit.into(),
        })
    }
    pub fn started(&mut self) -> bool {
        if self.observed {
            return true;
        }
        if self.pids.is_none() {
            let Ok(output) = Command::new(CTL)
                .args([
                    "--user",
                    "show",
                    "--value",
                    "--property=ControlGroup",
                    &self.unit,
                ])
                .stderr(Stdio::null())
                .output()
            else {
                return false;
            };
            if !output.status.success() {
                return false;
            }
            let group = String::from_utf8_lossy(&output.stdout);
            let group = group.trim();
            if !group.starts_with('/') || group.split('/').any(|s| s == "..") {
                return false;
            }
            self.pids = Some(
                Path::new("/sys/fs/cgroup")
                    .join(group.trim_start_matches('/'))
                    .join("cgroup.procs"),
            );
        }
        let Ok(pids) = fs::read_to_string(self.pids.as_ref().unwrap()) else {
            return false;
        };
        for pid in pids.lines().filter_map(|s| s.parse::<u32>().ok()) {
            let p = Path::new("/proc").join(pid.to_string());
            let (Ok(status), Ok(cgroup), Ok(cmdline)) = (
                fs::read_to_string(p.join("status")),
                fs::read_to_string(p.join("cgroup")),
                fs::read(p.join("cmdline")),
            ) else {
                continue;
            };
            if matches_process(&status, &cgroup, &cmdline, &self.unit, &self.command) {
                // Recheck the request group after reading the executable data.
                if fs::read_to_string(p.join("cgroup")).ok().as_deref() == Some(&cgroup) {
                    self.observed = true;
                    return true;
                }
            }
        }
        false
    }
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let status = self.child.try_wait()?;
        Ok(status)
    }
    fn empty(&self) -> bool {
        let Ok(output) = Command::new(CTL)
            .args([
                "--user",
                "show",
                "--property=LoadState",
                "--property=ActiveState",
                "--property=ControlGroup",
                &self.unit,
            ])
            .stderr(Stdio::null())
            .output()
        else {
            return false;
        };
        if !output.status.success() {
            return false;
        }
        let data = String::from_utf8_lossy(&output.stdout);
        if data.lines().any(|s| s == "LoadState=not-found") {
            return true;
        }
        if !data
            .lines()
            .any(|s| s == "ActiveState=inactive" || s == "ActiveState=failed")
        {
            return false;
        }
        let Some(group) = data.lines().find_map(|s| s.strip_prefix("ControlGroup=")) else {
            return false;
        };
        if group.is_empty() {
            return true;
        }
        if !group.starts_with('/') || group.split('/').any(|s| s == "..") {
            return false;
        }
        let path = Path::new("/sys/fs/cgroup")
            .join(group.trim_start_matches('/'))
            .join("cgroup.events");
        match fs::read_to_string(path) {
            Ok(events) => events.lines().any(|s| s == "populated 0"),
            Err(e) => e.kind() == io::ErrorKind::NotFound,
        }
    }
    pub fn cancel(&mut self) -> bool {
        if self.stopped {
            return true;
        }
        let _ = fs::remove_file(&self.permit);
        if self.try_wait().ok().flatten().is_some() && self.empty() {
            self.stopped = true;
            return true;
        }
        let until = Instant::now() + Duration::from_secs(4);
        loop {
            let _ = Command::new(CTL)
                .args(["--user", "stop", &self.unit])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            // The runner must have finished registering its unit before absence is conclusive.
            let exited = self.try_wait().ok().flatten().is_some();
            if exited && self.empty() {
                self.stopped = true;
                return true;
            }
            if Instant::now() >= until {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        // Reap a stuck systemd-run and repeat stop to cover registration in flight.
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = Command::new(CTL)
            .args(["--user", "stop", &self.unit])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        false
    }
}
impl Drop for Sudo {
    fn drop(&mut self) {
        // Even after the main process exits, descendants may still occupy the service.
        let _ = self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn invocation() -> Invocation {
        Invocation::parse(
            &["--impact", "test", "--", "/bin/echo", "", "$HOME", "a b"].map(str::to_owned),
            "/tmp".into(),
        )
        .unwrap()
    }
    #[test]
    fn literal_arguments_and_cache_policy_reach_sudo() {
        let inv = invocation();
        for cache in [false, true] {
            let args = arguments(&inv, cache, "keyveil-test.service", "/tmp/test.permit");
            assert!(
                args.iter()
                    .any(|s| s == "--property=ConditionPathExists=/tmp/test.permit")
            );
            let target = args
                .iter()
                .position(|a| a == "/run/wrappers/bin/sudo")
                .unwrap();
            assert_eq!(&args[target + 1..], inv.sudo_arguments(cache));
            assert!(args.iter().any(|a| a == "--expand-environment=no"));
            assert!(
                args.iter()
                    .any(|a| a == "--property=KillMode=control-group")
            );
        }
    }
    #[test]
    fn start_requires_root_exact_request_cgroup_and_literal_command() {
        let expected = command_bytes(&invocation());
        let status = "Uid:\t0\t0\t0\t0\n";
        let group = "0::/user.slice/keyveil-test.service\n";
        assert!(matches_process(
            status,
            group,
            &expected,
            "keyveil-test.service",
            &expected
        ));
        assert!(!matches_process(
            "Uid:\t1000\t1000\t1000\t1000",
            group,
            &expected,
            "keyveil-test.service",
            &expected
        ));
        assert!(!matches_process(
            status,
            "0::/other/keyveil-test.service/child",
            &expected,
            "keyveil-test.service",
            &expected
        ));
        assert!(!matches_process(
            status,
            group,
            b"/bin/echo\0",
            "keyveil-test.service",
            &expected
        ));
    }
}
