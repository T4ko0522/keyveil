//! A user service owns the controlling terminal. Only sudo owns authentication timestamps.
use crate::{streams, terminal};
use keyveil_agent::Invocation;
use rustix::{net::sockopt::socket_peercred, process::getuid};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::{
        linux::net::SocketAddrExt,
        unix::{
            net::{SocketAddr, UnixListener, UnixStream},
            process::ExitStatusExt,
        },
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use keyveil_core::host::Program;
const DENIED: io::ErrorKind = io::ErrorKind::PermissionDenied;
const LIMIT: Duration = Duration::from_secs(120);

fn scope(cache: bool, id: &str, daemon: i32, sid: i32) -> String {
    if cache {
        format!("cache-{daemon}-{sid}")
    } else {
        id.to_owned()
    }
}
// Return the validated cache policy. A mismatched peer never reaches the launch handshake.
fn authorize_scope(key: &str, id: &str, daemon: i32, pid: i32) -> io::Result<bool> {
    let cache = key.starts_with("cache-");
    if scope(cache, id, daemon, sid(pid)?) != key {
        return Err(DENIED.into());
    }
    Ok(cache)
}
fn accepting(idle: Duration) -> bool {
    idle < Duration::from_secs(300)
}
fn sid(pid: i32) -> io::Result<i32> {
    if pid < 0 {
        return Err(DENIED.into());
    }
    let pid = if pid == 0 {
        None
    } else {
        Some(rustix::process::Pid::from_raw(pid).ok_or(DENIED)?)
    };
    Ok(rustix::process::getsid(pid)?.as_raw_nonzero().get())
}
fn daemon_pid(dir: &Path) -> io::Result<i32> {
    let socket = UnixStream::connect(dir.join("daemon.sock"))?;
    let peer = socket_peercred(socket)?;
    if peer.uid != getuid() {
        return Err(DENIED.into());
    }
    Ok(peer.pid.as_raw_nonzero().get())
}
fn peer_pid(socket: &UnixStream) -> io::Result<i32> {
    let peer = socket_peercred(socket)?;
    let pid = peer.pid.as_raw_nonzero().get();
    if peer.uid != getuid() || fs::read_link(format!("/proc/{pid}/exe"))? != env::current_exe()? {
        return Err(DENIED.into());
    }
    Ok(pid)
}
fn group(pid: i32, unit: &str) -> io::Result<PathBuf> {
    let groups = fs::read_to_string(format!("/proc/{pid}/cgroup"))?;
    let path = groups
        .lines()
        .find_map(|line| line.strip_prefix("0::/"))
        .ok_or(DENIED)?;
    if path.split('/').any(|part| part == "..") || path.rsplit('/').next() != Some(unit) {
        return Err(DENIED.into());
    }
    Ok(Path::new("/sys/fs/cgroup").join(path).join("cgroup.procs"))
}
fn endpoint(unit: &str) -> io::Result<SocketAddr> {
    SocketAddr::from_abstract_name(format!("{}-{unit}", getuid().as_raw()))
}
// Reject characters interpreted by systemd's specifier/environment and command
// parsers rather than relying on version-specific expansion switches.
pub(super) fn service_path(path: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    if !path.is_absolute()
        || path
            .as_os_str()
            .as_bytes()
            .iter()
            .any(|b| matches!(b, b'$' | b'%' | b'\\' | b'\'' | b'"' | 0..=31 | 127))
        || path
            .as_os_str()
            .as_bytes()
            .split(|b| *b == b'/')
            .any(|p| p == b"..")
    {
        return Err(DENIED.into());
    }
    Ok(())
}
pub fn permit(dir: &Path, id: &str) -> io::Result<PathBuf> {
    service_path(dir)?;
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        || getuid().is_root()
    {
        return Err(DENIED.into());
    }
    let path = dir.join(format!("{id}.permit"));
    if !path.is_file() {
        return Err(DENIED.into());
    }
    Ok(path)
}
pub fn connect(cache: bool, id: &str, dir: &Path) -> io::Result<(UnixStream, String, PathBuf)> {
    let grant = permit(dir, id)?;
    let executable = env::current_exe()?;
    service_path(&executable)?;
    let key = scope(cache, id, daemon_pid(dir)?, sid(0)?);
    let unit = format!("keyveil-sudo-{key}.service");
    let addr = endpoint(&unit)?;
    let mut socket = match UnixStream::connect_addr(&addr) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
            let status = Program::SystemdRun
                .command()
                .args([
                    "--user",
                    "--quiet",
                    "--collect",
                    "--service-type=exec",
                    "--description=Keyveil",
                    "--property=TimeoutStopSec=2s",
                    "--property=KillMode=control-group",
                    &format!("--unit={unit}"),
                    &format!("--property=ConditionPathExists={}", grant.display()),
                    &format!(
                        "--property=ConditionPathExists=/proc/{}",
                        std::process::id()
                    ),
                    "--",
                ])
                .arg(executable)
                .arg("sudo-session")
                .arg(dir)
                .arg(&key)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .status()?;
            if !status.success() {
                return Err(DENIED.into());
            }
            let start = Instant::now();
            loop {
                match UnixStream::connect_addr(&addr) {
                    Ok(s) => break s,
                    Err(e)
                        if e.kind() == io::ErrorKind::ConnectionRefused
                            && start.elapsed() < Duration::from_secs(2) =>
                    {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        Err(e) => return Err(e),
    };
    let pids = group(peer_pid(&socket)?, &unit)?;
    socket.set_write_timeout(Some(Duration::from_secs(1)))?;
    socket.write_all(id.as_bytes())?;
    socket.set_read_timeout(Some(Duration::from_secs(2)))?;
    streams::send(&socket)?;
    expect(&mut socket, b'R')?;
    Ok((socket, unit, pids))
}

fn expect(socket: &mut UnixStream, byte: u8) -> io::Result<()> {
    let mut reply = [0];
    socket.read_exact(&mut reply)?;
    if reply[0] != byte {
        return Err(DENIED.into());
    }
    Ok(())
}
fn wait_commit(socket: &mut UnixStream) -> io::Result<()> {
    socket.write_all(b"R")?;
    expect(socket, b'L')
}
pub fn launch(socket: &mut UnixStream) -> io::Result<u32> {
    socket.write_all(b"L")?;
    expect(socket, b'S')?;
    let mut pid = [0; 4];
    socket.read_exact(&mut pid)?;
    socket.set_nonblocking(true)?;
    Ok(u32::from_ne_bytes(pid))
}

// No executable or arguments are accepted over the socket. Recover the literal invocation
// from the connected Keyveil CLI. The launch gate is committed after preparation.
fn invocation(pid: i32) -> io::Result<Invocation> {
    let argv = fs::read_to_string(format!("/proc/{pid}/cmdline"))?;
    parse_invocation(&argv, fs::read_link(format!("/proc/{pid}/cwd"))?)
}
fn parse_invocation(argv: &str, cwd: PathBuf) -> io::Result<Invocation> {
    let mut args = argv.split_terminator('\0').skip(1);
    if args.next() != Some("sudo") {
        return Err(DENIED.into());
    }
    Invocation::parse(&args.map(str::to_owned).collect::<Vec<_>>(), cwd).map_err(|_| DENIED.into())
}
fn sudo_command(inv: &Invocation, cache: bool) -> Command {
    let mut cmd = Program::Sudo.command();
    cmd.args(inv.sudo_arguments(cache))
        .env("SUDO_ASKPASS", Program::False.path())
        .current_dir(&inv.cwd)
        .stdin(Stdio::null());
    cmd
}

fn active(socket: &mut UnixStream, grant: &Path) -> bool {
    grant.is_file()
        && matches!(socket.read(&mut [0]), Err(e) if e.kind()==io::ErrorKind::WouldBlock)
}

fn execute(
    mut socket: UnixStream,
    dir: &Path,
    key: &str,
    daemon: i32,
    pids: &Path,
) -> io::Result<()> {
    let pid = peer_pid(&socket)?;
    socket.set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut bytes = [0; 36];
    socket.read_exact(&mut bytes)?;
    let id = std::str::from_utf8(&bytes).map_err(|_| DENIED)?;
    let cache = authorize_scope(key, id, daemon, pid)?;
    let grant = permit(dir, id)?;
    let (out, err) = streams::receive(&socket)?;
    let inv = invocation(pid)?;
    if peer_pid(&socket)? != pid || daemon_pid(dir)? != daemon {
        return Err(DENIED.into());
    }
    wait_commit(&mut socket)?;
    socket.set_nonblocking(true)?;
    if !active(&mut socket, &grant) {
        return Err(DENIED.into());
    }
    let start = Instant::now();
    let mut child = sudo_command(&inv, cache).stdout(out).stderr(err).spawn()?;
    socket.write_all(b"S")?;
    socket.write_all(&child.id().to_ne_bytes())?;
    loop {
        if !active(&mut socket, &grant) || start.elapsed() >= LIMIT {
            // Exiting the main process stops the entire service, including descendants.
            return Err(DENIED.into());
        }
        if let Some(status) = child.try_wait()? {
            let me = std::process::id().to_string();
            if fs::read_to_string(pids)?.trim() != me {
                return Err(DENIED.into());
            }
            return socket.write_all(&status.into_raw().to_ne_bytes());
        }
        thread::sleep(Duration::from_millis(15));
    }
}

pub fn serve(dir: &Path, key: &str) -> io::Result<()> {
    let unit = format!("keyveil-sudo-{key}.service");
    let pids = group(std::process::id() as i32, &unit)?;
    let daemon = daemon_pid(dir)?;
    let (mut master, _slave) = terminal::attach()?;
    thread::spawn(move || {
        let _ = io::copy(&mut master, &mut io::sink());
    });
    let listener = UnixListener::bind_addr(&endpoint(&unit)?)?;
    listener.set_nonblocking(true)?;
    let cache = key.starts_with("cache-");
    let mut idle = Instant::now();
    while accepting(idle.elapsed()) && Path::new(&format!("/proc/{daemon}")).exists() {
        match listener.accept() {
            Ok((socket, _)) => {
                if peer_pid(&socket).is_err() {
                    continue;
                }
                execute(socket, dir, key, daemon, &pids)?;
                if !cache {
                    break;
                }
                idle = Instant::now();
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50))
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_lookup_rejects_negative_process_ids() {
        assert!(sid(-1).is_err());
        assert_eq!(sid(0).unwrap(), sid(std::process::id() as i32).unwrap());
    }
    #[test]
    fn service_paths_reject_expansion_and_command_prefixes() {
        for path in [
            "/run/user/1000/keyveil",
            "/nix/store/abc-keyveil/bin/keyveil",
            "/tmp/a b/日本語",
        ] {
            assert!(service_path(Path::new(path)).is_ok());
        }
        for path in [
            "relative",
            "/tmp/$HOME",
            "/tmp/${USER}",
            "/tmp/%u",
            "/tmp/a\\b",
            "/tmp/a\nb",
            "/tmp/../run",
        ] {
            assert!(service_path(Path::new(path)).is_err(), "{path:?}");
        }
    }
    #[test]
    fn literal_arguments_and_cache_policy_reach_sudo() {
        let argv = "keyveil\0sudo\0--impact\0test\0--\0/bin/echo\0$HOME\0a b\0\0";
        let inv = parse_invocation(argv, "/tmp".into()).unwrap();
        assert_eq!(inv.arguments, ["$HOME", "a b", ""]);
        for cache in [false, true] {
            let cmd = sudo_command(&inv, cache);
            assert_eq!(cmd.get_program(), Program::Sudo.path());
            assert!(cmd.get_envs().any(|(name, value)| {
                name == "SUDO_ASKPASS" && value == Some(Program::False.path().as_os_str())
            }));
            assert_eq!(
                cmd.get_args().collect::<Vec<_>>(),
                inv.sudo_arguments(cache)
                    .iter()
                    .map(std::ffi::OsStr::new)
                    .collect::<Vec<_>>()
            );
            assert_eq!(cmd.get_current_dir(), Some(Path::new("/tmp")));
        }
        assert!(parse_invocation("keyveil\0logs\0", "/tmp".into()).is_err());
    }
    #[test]
    fn losing_either_grant_or_connection_stops_execution() {
        let grant = tempfile::NamedTempFile::new().unwrap();
        let (mut worker, client) = UnixStream::pair().unwrap();
        worker.set_nonblocking(true).unwrap();
        assert!(active(&mut worker, grant.path()));
        assert!(!active(&mut worker, &grant.path().join("missing")));
        // A concurrent spawn can briefly retain a copy until exec. Match the sudo stop path.
        let _duplicate = client.try_clone().unwrap();
        client.shutdown(std::net::Shutdown::Both).unwrap();
        drop(client);
        assert!(!active(&mut worker, grant.path()));
    }
    #[test]
    fn disconnect_or_invalid_commit_never_authorizes_launch() {
        for bytes in [b"".as_slice(), b"x", b"L"] {
            let (mut worker, mut client) = UnixStream::pair().unwrap();
            client.write_all(bytes).unwrap();
            client.shutdown(std::net::Shutdown::Write).unwrap();
            assert_eq!(wait_commit(&mut worker).is_ok(), bytes == b"L");
        }
    }
    #[test]
    fn reuse_is_limited_to_one_daemon_and_caller_session() {
        let first = scope(true, "a", 20, 30);
        assert_eq!(first, scope(true, "b", 20, 30));
        assert_ne!(first, scope(true, "b", 21, 30));
        assert_ne!(first, scope(true, "b", 20, 31));
        assert_ne!(first, scope(false, "a", 20, 30));
        assert_ne!(scope(false, "a", 20, 30), scope(false, "b", 20, 30));
    }
}

#[cfg(test)]
mod isolation;
