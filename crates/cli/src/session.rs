//! A user service owns the controlling terminal. Only sudo owns authentication timestamps.
mod approval;
mod binding;
#[cfg(test)]
pub(crate) mod boundary;
mod grant;
use crate::{streams, terminal};
pub(crate) use approval::{cancel_prompt, deliver};
pub(crate) use binding::{Binding, PinFacts};
use keyveil_agent::Invocation;
pub(crate) use keyveil_credentials::managed::sudo::broker_uid;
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
// Linux wait statuses occupy the low 16 bits. A separate full frame lets
// the caller distinguish an explicit prompt cancellation from a lost reply.
pub(crate) const CANCELLED_PROMPT: [u8; 4] = *b"CANC";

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
pub(crate) fn peer_pid(socket: &UnixStream) -> io::Result<i32> {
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
pub fn connect(
    cache: bool,
    id: &str,
    dir: &Path,
    binding: &Binding,
    generation: u64,
) -> io::Result<(UnixStream, String, PathBuf)> {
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
    socket.write_all(&binding.deadline.to_be_bytes())?;
    socket.write_all(&binding.digest)?;
    socket.write_all(&generation.to_be_bytes())?;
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
#[derive(Debug, PartialEq, Eq)]
enum Commit {
    Launch,
    Hold,
}
fn wait_commit(
    socket: &mut UnixStream,
    remaining: Duration,
    still_valid: impl Fn() -> io::Result<bool>,
) -> io::Result<Commit> {
    // The CLI rechecks the display lease after R. A poll already in flight
    // and a fresh poll can together take longer than one socket timeout.
    if remaining.is_zero() {
        return Err(DENIED.into());
    }
    let end = Instant::now() + remaining.min(LIMIT);
    socket.write_all(b"R")?;
    let mut reply = [0];
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        // Recheck a silent client without renewing the request deadline.
        socket.set_read_timeout(Some(left.min(Duration::from_secs(1))))?;
        match socket.read_exact(&mut reply) {
            Ok(()) => break,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) && still_valid()? =>
            {
                continue;
            }
            Err(error) => return Err(error),
        }
    }
    match reply[0] {
        b'L' => Ok(Commit::Launch),
        b'H' => Ok(Commit::Hold),
        _ => Err(DENIED.into()),
    }
}
pub fn hold(socket: &mut UnixStream) -> io::Result<()> {
    socket.write_all(b"H")?;
    expect(socket, b'H')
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
fn parse_invocation(argv: &str, cwd: PathBuf) -> io::Result<Invocation> {
    if !argv.ends_with('\0') {
        return Err(DENIED.into());
    }
    let mut args = argv.split_terminator('\0').skip(1);
    if !matches!(args.next(), Some("sudo" | "mcp-sudo")) {
        return Err(DENIED.into());
    }
    Invocation::parse(&args.map(str::to_owned).collect::<Vec<_>>(), cwd).map_err(|_| DENIED.into())
}
fn sudo_command(inv: &Invocation, cache: bool) -> Command {
    let mut cmd = Program::Sudo.command();
    cmd.args(inv.sudo_arguments(cache))
        .env("SUDO_ASKPASS", Program::AiAskpass.path())
        .current_dir(&inv.cwd)
        .stdin(Stdio::null());
    cmd
}

// Keep all checks on the service side. Only a committed request can
// yield a command, and its grant must stay live until the child exits.
enum Authorization {
    Held(grant::Grant),
    Launch(Box<Command>, grant::Grant, fs::File),
}

fn spawn_in_directory(
    command: &mut Command,
    directory: &fs::File,
) -> io::Result<std::process::Child> {
    use std::os::fd::AsRawFd;
    // chdir runs in the child before exec closes the descriptor. Never
    // re-resolve the caller's potentially movable directory by name.
    command
        .current_dir(format!("/proc/self/fd/{}", directory.as_raw_fd()))
        .spawn()
}

fn authorize_launch(
    socket: &mut UnixStream,
    dir: &Path,
    key: &str,
    daemon: i32,
    mut read_cmdline: impl FnMut(i32) -> io::Result<String>,
    now: impl Fn() -> u64,
    claim: impl FnOnce(keyveil_daemon::Launch) -> io::Result<()>,
) -> io::Result<Authorization> {
    let pid = peer_pid(socket)?;
    socket.set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut bytes = [0; 36];
    socket.read_exact(&mut bytes)?;
    let id = std::str::from_utf8(&bytes).map_err(|_| DENIED)?;
    let cache = authorize_scope(key, id, daemon, pid)?;
    let mut grant = grant::Grant::open(&permit(dir, id)?)?;
    let mut deadline = [0; 8];
    let mut digest = [0; 32];
    socket.read_exact(&mut deadline)?;
    socket.read_exact(&mut digest)?;
    let mut generation = [0; 8];
    socket.read_exact(&mut generation)?;
    let deadline = u64::from_be_bytes(deadline);
    let (out, err) = streams::receive(socket)?;
    let mut recover = || {
        let argv = read_cmdline(pid)?;
        parse_invocation(&argv, fs::read_link(format!("/proc/{pid}/cwd"))?)
    };
    let inv = recover()?;
    let binding = Binding::capture(&inv, id, cache, deadline)?;
    binding.verify_peer(pid)?;
    if binding.digest != digest
        || now() >= deadline
        || peer_pid(socket)? != pid
        || daemon_pid(dir)? != daemon
    {
        return Err(DENIED.into());
    }
    let mut command = sudo_command(&inv, cache);
    command.stdout(out).stderr(err);
    let remaining = Duration::from_millis(deadline.saturating_sub(now()));
    let commit = wait_commit(socket, remaining, || {
        Ok(now() < deadline && grant.unused() && daemon_pid(dir)? == daemon)
    })?;
    socket.set_nonblocking(true)?;
    if now() >= deadline || peer_pid(socket)? != pid || daemon_pid(dir)? != daemon {
        return Err(DENIED.into());
    }
    if commit == Commit::Hold {
        binding.verify_peer(pid)?;
        binding.matches(&recover()?, id, cache, deadline)?;
        if now() >= deadline || !grant.pending(socket) {
            return Err(DENIED.into());
        }
        socket.write_all(b"H")?;
        return Ok(Authorization::Held(grant));
    }
    grant.claim()?;
    claim(keyveil_daemon::Launch {
        id: id.into(),
        digest: binding.digest,
        deadline_ms: deadline,
        cache,
        generation: u64::from_be_bytes(generation),
        terminal: std::process::id() as i32,
        presenter: pid,
        sid: sid(pid)?,
    })?;
    binding.verify_peer(pid)?;
    binding.matches(&recover()?, id, cache, deadline)?;
    Binding::verify_target(&inv)?;
    if now() >= deadline
        || peer_pid(socket)? != pid
        || daemon_pid(dir)? != daemon
        || !grant.active(socket)
    {
        return Err(DENIED.into());
    }
    Ok(Authorization::Launch(
        Box::new(command),
        grant,
        binding.into_directory(),
    ))
}

// The service consumes a decision made on the presentation connection.
// A matching marker on disk is insufficient, even when the peer owns it.
fn claim_approval(dir: &Path, daemon: i32, launch: keyveil_daemon::Launch) -> io::Result<()> {
    let mut client = keyveil_daemon::Client::connect(&dir.join("daemon.sock"))?;
    if client.peer_pid()? != daemon {
        return Err(DENIED.into());
    }
    let exe = fs::read_link(format!("/proc/{daemon}/exe"))?;
    if keyveil_core::host::executable_name(&exe) != Some("keyveild") {
        return Err(DENIED.into());
    }
    keyveil_core::executable::pin(&exe)?;
    let expected = keyveil_daemon::Event::Granted {
        id: launch.id.clone(),
    };
    if client.send(&keyveil_daemon::Command::ClaimSudo(launch))? != expected {
        return Err(DENIED.into());
    }
    Ok(())
}

enum SessionResult {
    Held(grant::Grant),
    Finished,
}

fn execute(
    mut socket: UnixStream,
    dir: &Path,
    key: &str,
    daemon: i32,
    pids: &Path,
) -> io::Result<SessionResult> {
    let display_uid = broker_uid()?;
    if display_uid == getuid().as_raw() {
        return Err(DENIED.into());
    }
    // Bind before the client can observe R and nominate this terminal PID.
    let listener = approval::Listener::bind()?;
    let mut display = None;
    let authorization = authorize_launch(
        &mut socket,
        dir,
        key,
        daemon,
        |pid| fs::read_to_string(format!("/proc/{pid}/cmdline")),
        crate::now_ms,
        |launch| {
            let connection = listener.receive(display_uid, &launch)?;
            let deadline = launch.deadline_ms;
            claim_approval(dir, daemon, launch)?;
            display = Some((connection, deadline));
            Ok(())
        },
    )?;
    let (mut command, grant, directory) = match authorization {
        Authorization::Held(grant) => return Ok(SessionResult::Held(grant)),
        Authorization::Launch(command, grant, directory) => (command, grant, directory),
    };
    let (mut display, deadline) = display.ok_or(DENIED)?;
    if crate::now_ms() >= deadline || !approval::active(&mut display) {
        return Err(DENIED.into());
    }
    let start = Instant::now();
    let mut child = spawn_in_directory(&mut command, &directory)?;
    let status = wait_for_sudo(
        &mut socket,
        &grant,
        &mut child,
        start,
        &mut display,
        deadline,
    )?;
    let me = std::process::id().to_string();
    if fs::read_to_string(pids)?.trim() != me {
        return Err(DENIED.into());
    }
    socket.write_all(&status.into_raw().to_ne_bytes())?;
    Ok(SessionResult::Finished)
}

fn wait_for_sudo(
    socket: &mut UnixStream,
    grant: &grant::Grant,
    child: &mut std::process::Child,
    start: Instant,
    display: &mut UnixStream,
    deadline: u64,
) -> io::Result<std::process::ExitStatus> {
    // Ask our unreaped child to stop immediately. Service teardown can lag
    // behind revocation and still has to clean up the full cgroup.
    let pid = rustix::process::Pid::from_child(child);
    let stop = || {
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
    };
    display
        .write_all(&child.id().to_be_bytes())
        .and_then(|()| socket.write_all(b"S"))
        .and_then(|()| socket.write_all(&child.id().to_ne_bytes()))
        .inspect_err(|_| stop())?;
    loop {
        if !grant.active(socket) || crate::now_ms() >= deadline || start.elapsed() >= LIMIT {
            stop();
            return Err(DENIED.into());
        }
        match approval::monitor(display) {
            approval::Display::Active => (),
            state => {
                stop();
                if matches!(state, approval::Display::CancelledPrompt) {
                    socket.write_all(&CANCELLED_PROMPT)?;
                }
                return Err(DENIED.into());
            }
        }
        if let Some(status) = child.try_wait()? {
            return Ok(status);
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
    accept_requests(&listener, daemon, key.starts_with("cache-"), |socket| {
        execute(socket, dir, key, daemon, &pids)
    })
}

fn accept_requests(
    listener: &UnixListener,
    daemon: i32,
    cache: bool,
    mut execute: impl FnMut(UnixStream) -> io::Result<SessionResult>,
) -> io::Result<()> {
    listener.set_nonblocking(true)?;
    let mut idle = Instant::now();
    let mut held: Option<grant::Grant> = None;
    while accepting(idle.elapsed()) && Path::new(&format!("/proc/{daemon}")).exists() {
        if held.as_ref().is_some_and(|grant| !grant.unused()) {
            return Err(DENIED.into());
        }
        match listener.accept() {
            Ok((socket, _)) => {
                if peer_pid(&socket).is_err() {
                    continue;
                }
                match execute(socket)? {
                    SessionResult::Held(grant) if !cache => held = Some(grant),
                    SessionResult::Finished if !cache => break,
                    _ => (),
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
    fn child_enters_the_reviewed_directory_even_if_its_name_changes() {
        const CHECK: &str = "KEYVEIL_TEST_EXPECTED_DIRECTORY";
        if let Some(expected) = env::var_os(CHECK) {
            assert_eq!(env::current_dir().unwrap(), PathBuf::from(expected));
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().join("cwd");
        let moved = dir.path().join("reviewed");
        fs::create_dir(&cwd).unwrap();
        let inv =
            parse_invocation("keyveil\0sudo\0--impact\0test\0--\0/bin/sh\0", cwd.clone()).unwrap();
        let binding = Binding::capture(&inv, "test", false, 100).unwrap();
        let mut command = Command::new(env::current_exe().unwrap());
        command.current_dir(&cwd).env(CHECK, &moved).args([
            "--exact",
            "session::tests::child_enters_the_reviewed_directory_even_if_its_name_changes",
        ]);
        fs::rename(&cwd, &moved).unwrap();
        fs::create_dir(&cwd).unwrap();
        assert!(
            spawn_in_directory(&mut command, &binding.into_directory())
                .unwrap()
                .wait()
                .unwrap()
                .success()
        );
    }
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
                name == "SUDO_ASKPASS"
                    && value.is_some_and(|path| {
                        let path = Path::new(path);
                        path.is_absolute() && path.ends_with("keyveil-ai-askpass")
                    })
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
    fn disconnect_or_invalid_commit_never_authorizes_launch() {
        for bytes in [b"".as_slice(), b"x", b"L"] {
            let (mut worker, mut client) = UnixStream::pair().unwrap();
            client.write_all(bytes).unwrap();
            client.shutdown(std::net::Shutdown::Write).unwrap();
            assert_eq!(
                wait_commit(&mut worker, LIMIT, || Ok(true)).is_ok(),
                bytes == b"L"
            );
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
