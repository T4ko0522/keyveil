//! Track the active request within its terminal service.
mod auth;
use keyveil_agent::Invocation;
use std::{
    fs,
    io::{self, Read},
    os::unix::{net::UnixStream, process::ExitStatusExt},
    path::Path,
    process::{ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use keyveil_core::host::Program;

pub struct Sudo {
    socket: UnixStream,
    status: [u8; 4],
    received: usize,
    unit: String,
    command: Vec<u8>,
    observed: bool,
    launched: Option<(u32, u64)>,
    stopped: bool,
    pids: std::path::PathBuf,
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

// Use the distributor-selected timeout and systemctl paths, never runtime PATH.
fn control_command() -> std::process::Command {
    let mut command = Program::Systemctl.bounded(Duration::from_millis(250));
    command
        .arg("--user")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    command
}

impl Sudo {
    pub fn prepare(inv: &Invocation, cache: bool, id: &str) -> io::Result<Self> {
        let dir = keyveil_daemon::runtime_dir()?;
        let permit = crate::session::permit(&dir, id)?;
        let (socket, unit, pids) = crate::session::connect(cache, id, &dir)?;
        Ok(Self {
            socket,
            status: [0; 4],
            received: 0,
            unit,
            command: command_bytes(inv),
            observed: false,
            launched: None,
            stopped: false,
            pids,
            permit,
        })
    }
    pub fn launch(&mut self) -> io::Result<()> {
        let since = crate::now_ms();
        self.launched = Some((crate::session::launch(&mut self.socket)?, since));
        Ok(())
    }
    pub fn authentication_rejected(&self) -> bool {
        self.launched.is_some_and(|(pid, since)| {
            auth::query(pid, &self.unit, since, crate::now_ms() + 1)
                .arg("--boot")
                .status()
                .is_ok_and(|s| s.success())
        })
    }
    pub fn started(&mut self) -> bool {
        if self.observed {
            return true;
        }
        let Ok(pids) = fs::read_to_string(&self.pids) else {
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
        match self.socket.read(&mut self.status[self.received..]) {
            Ok(0) => Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                self.received += n;
                if self.received < 4 {
                    return Ok(None);
                }
                self.stopped = true;
                Ok(Some(ExitStatus::from_raw(i32::from_ne_bytes(self.status))))
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }
    fn empty(&self) -> bool {
        let Ok(output) = control_command()
            .args([
                "show",
                "--property=LoadState",
                "--property=ActiveState",
                "--property=ControlGroup",
                &self.unit,
            ])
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
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
        let until = Instant::now() + Duration::from_secs(4);
        loop {
            let _ = control_command()
                .args(["--no-block", "stop", &self.unit])
                .stdout(Stdio::null())
                .status();
            if self.empty() {
                self.stopped = true;
                return true;
            }
            if Instant::now() >= until {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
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
    fn bounded_wait_terminates_unresponsive_control_command() {
        let control = control_command();
        assert_eq!(control.get_program(), Program::Timeout.path());
        assert_eq!(
            control.get_args().collect::<Vec<_>>(),
            [
                std::ffi::OsStr::new("--signal=KILL"),
                std::ffi::OsStr::new("0.25s"),
                Program::Systemctl.path().as_os_str(),
                std::ffi::OsStr::new("--user"),
            ]
        );
        let mut cmd = Program::Timeout.command();
        cmd.args(["--signal=KILL", "0.1s"])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", "sudo::tests::unresponsive_control_child"])
            .env("KEYVEIL_TEST_CONTROL_CHILD", "1")
            .stdout(Stdio::null());
        let start = Instant::now();
        assert!(!cmd.status().unwrap().success());
        assert!(start.elapsed() < Duration::from_secs(2));
    }
    #[test]
    fn unresponsive_control_child() {
        if std::env::var_os("KEYVEIL_TEST_CONTROL_CHILD").is_some() {
            thread::sleep(Duration::from_secs(30));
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
