//! Track the active request within its terminal service.
mod auth;
use keyveil_agent::Invocation;
use std::{
    fs,
    io::{self, Read, Seek, Write},
    os::unix::fs::MetadataExt,
    os::unix::{net::UnixStream, process::ExitStatusExt},
    path::Path,
    process::ExitStatus,
    thread,
    time::{Duration, Instant},
};

pub enum Completion {
    Exited(ExitStatus),
    CancelledPrompt,
}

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
    group: Group,
    permit: std::path::PathBuf,
}

struct Group {
    directory: fs::File,
    parent: fs::File,
    name: std::ffi::OsString,
    identity: (u64, u64),
    events: fs::File,
    kill: fs::File,
}

impl Group {
    fn open(pids: &Path, service: i32) -> io::Result<Self> {
        use rustix::fs::{Mode, OFlags, openat};
        let path = pids.parent().ok_or(io::ErrorKind::PermissionDenied)?;
        let parent = fs::File::open(path.parent().ok_or(io::ErrorKind::PermissionDenied)?)?;
        let name = path
            .file_name()
            .ok_or(io::ErrorKind::PermissionDenied)?
            .to_owned();
        let directory = fs::File::from(openat(
            &parent,
            name.as_os_str(),
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        let identity = directory.metadata()?;
        let events = openat(
            &directory,
            c"cgroup.events",
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let kill = openat(
            &directory,
            c"cgroup.kill",
            OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let mut members = fs::File::from(openat(
            &directory,
            c"cgroup.procs",
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        let mut processes = String::new();
        members.read_to_string(&mut processes)?;
        if !processes
            .lines()
            .any(|pid| pid.parse::<i32>().ok() == Some(service))
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self {
            directory,
            parent,
            name,
            identity: (identity.dev(), identity.ino()),
            events: events.into(),
            kill: kill.into(),
        })
    }

    fn empty(&mut self) -> bool {
        // A populated cgroup cannot be removed. Keep using the original inode
        // when systemd removes it or later reuses the same service name.
        if self.directory.metadata().is_ok_and(|m| m.nlink() == 0) {
            return true;
        }
        let mut events = String::new();
        let observed = self
            .events
            .rewind()
            .and_then(|()| self.events.read_to_string(&mut events));
        match observed {
            Ok(_) => events.lines().any(|line| line == "populated 0"),
            Err(error) if error.raw_os_error() == Some(libc::ENODEV) => self.removed(),
            Err(_) => false,
        }
    }

    fn removed(&self) -> bool {
        use rustix::{
            fs::{AtFlags, statat},
            io::Errno,
        };
        // kernfs retains a nonzero link count after removal. Only an inactive
        // events FD together with disappearance of this inode confirms it.
        match statat(
            &self.parent,
            self.name.as_os_str(),
            AtFlags::SYMLINK_NOFOLLOW,
        ) {
            Ok(current) => (current.st_dev, current.st_ino) != self.identity,
            Err(Errno::NOENT) => true,
            Err(_) => false,
        }
    }

    fn kill(&mut self) -> io::Result<()> {
        self.kill.rewind()?;
        self.kill.write_all(b"1")
    }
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

impl Sudo {
    pub fn prepare(
        inv: &Invocation,
        cache: bool,
        id: &str,
        binding: &crate::session::Binding,
        generation: u64,
    ) -> io::Result<Self> {
        let dir = keyveil_daemon::runtime_dir()?;
        let permit = crate::session::permit(&dir, id)?;
        let (socket, unit, pids) = crate::session::connect(cache, id, &dir, binding, generation)?;
        let group = Group::open(&pids, crate::session::peer_pid(&socket)?)?;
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
            group,
            permit,
        })
    }
    pub fn abandon(mut self) {
        // No L was sent. Dropping the connection aborts preparation without
        // revoking the daemon grant needed for a fresh presentation.
        self.stopped = true;
    }
    pub fn hold(mut self) -> io::Result<()> {
        // A confirmed hold preserves the terminal and the unconsumed grant.
        self.stopped = true;
        crate::session::hold(&mut self.socket)
    }
    pub fn service_pid(&self) -> io::Result<i32> {
        crate::session::peer_pid(&self.socket)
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
    pub(crate) fn has_partial_exit(&self) -> bool {
        self.received > 0 && self.received < self.status.len()
    }
    pub fn try_wait(&mut self) -> io::Result<Option<Completion>> {
        // Only after the spawn acknowledgement does the nonblocking status stream begin.
        if self.launched.is_none() {
            return Err(io::ErrorKind::NotConnected.into());
        }
        while self.received < self.status.len() {
            match self.socket.read(&mut self.status[self.received..]) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.received += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) => return Err(e),
            }
        }
        if self.status == crate::session::CANCELLED_PROMPT {
            return Ok(Some(Completion::CancelledPrompt));
        }
        self.stopped = true;
        Ok(Some(Completion::Exited(ExitStatus::from_raw(
            i32::from_ne_bytes(self.status),
        ))))
    }
    pub fn cancel(&mut self) -> bool {
        if self.stopped {
            return true;
        }
        let _ = fs::remove_file(&self.permit);
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
        let started = Instant::now();
        let mut kill_requested = false;
        loop {
            if self.group.empty() {
                self.stopped = true;
                return true;
            }
            if !kill_requested && started.elapsed() >= Duration::from_secs(2) {
                // The disconnected session exits and systemd signals its
                // children. Escalate using the pinned cgroup if any remain.
                kill_requested = self.group.kill().is_ok();
            }
            if started.elapsed() >= Duration::from_secs(4) {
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
pub(super) mod tests {
    use super::*;
    pub(crate) fn fixture(directory: &Path) -> (Sudo, UnixStream) {
        fs::create_dir(directory).unwrap();
        fs::write(directory.join("cgroup.events"), b"populated 1\n").unwrap();
        fs::write(directory.join("cgroup.kill"), b"").unwrap();
        let pids = directory.join("cgroup.procs");
        fs::write(&pids, format!("{}\n", std::process::id())).unwrap();
        let permit = directory.parent().unwrap().join("request.permit");
        fs::write(&permit, b"").unwrap();
        let (socket, peer) = UnixStream::pair().unwrap();
        (
            Sudo {
                socket,
                status: [0; 4],
                received: 0,
                unit: "keyveil-fixture.service".into(),
                command: Vec::new(),
                observed: false,
                launched: None,
                stopped: false,
                group: Group::open(&pids, std::process::id() as i32).unwrap(),
                pids,
                permit,
            },
            peer,
        )
    }

    #[test]
    fn an_invalid_launch_acknowledgement_is_not_an_exit_status() {
        let tmp = tempfile::tempdir().unwrap();
        let group = tmp.path().join("group");
        let (mut sudo, mut peer) = fixture(&group);
        fs::write(group.join("cgroup.events"), b"populated 0\n").unwrap();
        peer.write_all(&[0; 5]).unwrap();
        assert!(sudo.launch().is_err());
        assert!(sudo.try_wait().is_err());
    }

    #[test]
    fn cancellation_cannot_kill_a_replacement_group_at_the_same_path() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("original");
        let (mut sudo, mut peer) = fixture(&path);
        let previous = root.path().join("previous");
        fs::rename(&path, &previous).unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("cgroup.events"), b"populated 1\n").unwrap();
        fs::write(path.join("cgroup.kill"), b"").unwrap();
        let observed = previous.clone();
        let kernel = thread::spawn(move || {
            let started = Instant::now();
            while fs::read(observed.join("cgroup.kill")).unwrap() != b"1" {
                assert!(started.elapsed() < Duration::from_secs(6));
                thread::sleep(Duration::from_millis(10));
            }
            fs::write(observed.join("cgroup.events"), b"populated 0\n").unwrap();
        });
        assert!(sudo.cancel());
        kernel.join().unwrap();
        assert!(fs::read(path.join("cgroup.kill")).unwrap().is_empty());
        assert!(!sudo.permit.exists());
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    fn a_kill_request_without_readable_state_never_confirms_cancellation() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("group");
        let (mut sudo, _peer) = fixture(&path);
        fs::write(path.join("cgroup.events"), [0xff]).unwrap();
        assert!(!sudo.cancel());
        assert_eq!(fs::read(path.join("cgroup.kill")).unwrap(), b"1");
        // The fixture has no real processes to clean up on Drop.
        sudo.stopped = true;
    }

    #[test]
    fn a_removed_group_does_not_inspect_or_stop_a_reused_service_name() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("group");
        let (mut sudo, _peer) = fixture(&path);
        // A retired kernel cgroup can no longer supply events through its FD.
        fs::write(path.join("cgroup.events"), [0xff]).unwrap();
        fs::remove_dir_all(&path).unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("cgroup.events"), b"populated 1\n").unwrap();
        fs::write(path.join("cgroup.kill"), b"").unwrap();
        assert!(sudo.cancel());
        assert!(fs::read(path.join("cgroup.kill")).unwrap().is_empty());
    }

    #[test]
    fn a_live_group_stays_active_when_its_original_name_is_reused() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("group");
        let (mut sudo, _peer) = fixture(&path);
        assert!(!sudo.group.removed());
        fs::rename(&path, root.path().join("renamed")).unwrap();
        assert!(sudo.group.removed());
        assert!(!sudo.group.empty());
        fs::create_dir(&path).unwrap();
        assert!(sudo.group.removed());
        assert!(!sudo.group.empty());
        fs::write(root.path().join("renamed/cgroup.events"), [0xff]).unwrap();
        assert!(!sudo.group.empty());
        // The fixture has no real processes to clean up on Drop.
        sudo.stopped = true;
    }

    #[test]
    fn missing_kernel_control_files_are_never_created() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("cgroup.events"), b"populated 1\n").unwrap();
        assert!(Group::open(&root.path().join("cgroup.procs"), std::process::id() as i32).is_err());
        assert!(!root.path().join("cgroup.kill").exists());
    }

    #[test]
    fn preparation_rejects_a_group_that_no_longer_contains_the_service() {
        let root = tempfile::tempdir().unwrap();
        let (sudo, _peer) = fixture(&root.path().join("group"));
        fs::write(&sudo.pids, b"2147483647\n").unwrap();
        assert!(Group::open(&sudo.pids, std::process::id() as i32).is_err());
        assert!(
            fs::read(sudo.pids.with_file_name("cgroup.kill"))
                .unwrap()
                .is_empty()
        );
        // The fixture has no running service or command.
        let mut sudo = sudo;
        sudo.stopped = true;
    }

    fn invocation() -> Invocation {
        Invocation::parse(
            &["--impact", "test", "--", "/bin/echo", "", "$HOME", "a b"].map(str::to_owned),
            "/tmp".into(),
        )
        .unwrap()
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
