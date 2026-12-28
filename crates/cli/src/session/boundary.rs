//! Exercise the service up to the actual spawn boundary without invoking sudo.
//! Use the current peer's real PID, executable, cwd, SID and output descriptors.
//! The fixture supplies cmdline, clock and the daemon's claim decision.
use super::*;
use std::{
    net::Shutdown,
    os::unix::fs::{OpenOptionsExt, symlink},
    sync::atomic::{AtomicU64, Ordering},
};

const ID: &str = "00000000-0000-0000-0000-000000000008";
const NOW: u64 = 42;
const DEADLINE: u64 = NOW + 30_000;
const MARKER: &str = "keyveil-argv-confirmed";

fn permit_file(dir: &Path) -> PathBuf {
    let path = dir.join(format!("{ID}.permit"));
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    path
}

struct Fixture {
    dir: tempfile::TempDir,
    executable: PathBuf,
    grant: PathBuf,
    argv: String,
    _daemon: UnixListener,
}

impl Fixture {
    fn system(verb: &str) -> Self {
        let mut fixture = Self::new(verb);
        fixture.argv = fixture
            .argv
            .replace(fixture.executable.to_str().unwrap(), "/bin/sh");
        fixture
    }

    fn new(verb: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("probe");
        symlink(env::current_exe().unwrap(), &executable).unwrap();
        let daemon = UnixListener::bind(dir.path().join("daemon.sock")).unwrap();
        let grant = permit_file(dir.path());
        let module = module_path!().split_once("::").unwrap().1;
        let argv = format!(
            "keyveil\0{verb}\0--impact\0test\0--\0{}\0--exact\0{module}::only_the_verified_arguments_reach_the_test_process_once\0--nocapture\0--\0\0a\nb\0\"\0$HOME\0\0",
            executable.display()
        );
        Self {
            dir,
            executable,
            grant,
            argv,
            _daemon: daemon,
        }
    }

    fn send(&self, cli: &mut UnixStream, cache: bool, deadline: u64, id: &str) -> io::Result<()> {
        let inv = parse_invocation(&self.argv, env::current_dir()?)?;
        let shown = Binding::capture(&inv, id, cache, deadline)?;
        cli.write_all(ID.as_bytes())?;
        cli.write_all(&deadline.to_be_bytes())?;
        cli.write_all(&shown.digest)?;
        cli.write_all(&3_u64.to_be_bytes())?;
        streams::send(cli)
    }

    fn attempt(&self, cache: bool, change: Change) -> io::Result<Command> {
        self.request(cache, change, b'L')?.ok_or(DENIED.into())
    }

    fn request(&self, cache: bool, change: Change, commit: u8) -> io::Result<Option<Command>> {
        let dir = self.dir.path();
        // Use tiny private files for replacement tests. Never open the
        // running test executable for writing, even through a symlink.
        let mut original = if matches!(change, Change::ReplaceFile | Change::Append) {
            fs::remove_file(&self.executable).unwrap();
            let mut file = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o700)
                .open(&self.executable)
                .unwrap();
            file.write_all(b"probe").unwrap();
            Some(file)
        } else {
            None
        };
        let daemon = daemon_pid(dir).unwrap();
        let key = scope(cache, ID, daemon, sid(0).unwrap());
        let (mut service, mut cli) = UnixStream::pair().unwrap();
        cli.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        let mut late_client = cli.try_clone().unwrap();
        let clock = AtomicU64::new(NOW);
        let mut reads = 0;
        thread::scope(|scope| {
            let now = &clock;
            let worker = scope.spawn(move || {
                let read_cmdline = |pid| {
                    assert_eq!(pid, std::process::id() as i32);
                    reads += 1;
                    if reads == 2
                        && let Change::AfterCommit(action) = change
                    {
                        // The launch byte has been accepted and the original
                        // permit consumed. Change the OS state during the last
                        // /proc read, before a command can leave authorization.
                        assert_eq!(fs::read(&self.grant).unwrap(), b"L");
                        action.apply(self, &mut late_client, now);
                    }
                    Ok(match change {
                        Change::Arguments if reads == 2 => self.argv.replace("\0\0a", "\0a"),
                        Change::Unreadable if reads == 2 => return Err(DENIED.into()),
                        _ => self.argv.clone(),
                    })
                };
                authorize_launch(
                    &mut service,
                    dir,
                    &key,
                    daemon,
                    read_cmdline,
                    || now.load(Ordering::Acquire),
                    |launch| {
                        if matches!(change, Change::Unapproved) {
                            return Err(DENIED.into());
                        }
                        check_claim(launch)
                    },
                )
                .map(authorized_command)
            });
            self.send(&mut cli, cache, DEADLINE, ID).unwrap();
            expect(&mut cli, b'R').unwrap();
            match change {
                Change::Revoke => fs::remove_file(&self.grant).unwrap(),
                Change::ReplaceGrant => {
                    fs::remove_file(&self.grant).unwrap();
                    permit_file(dir);
                }
                Change::ReplaceFile => {
                    let mut replacement = tempfile::NamedTempFile::new_in(dir).unwrap();
                    replacement.write_all(b"probe").unwrap();
                    replacement.persist(&self.executable).unwrap();
                }
                Change::Append => original.as_mut().unwrap().write_all(b"!").unwrap(),
                Change::Retarget => {
                    fs::remove_file(&self.executable).unwrap();
                    symlink(&self.grant, &self.executable).unwrap();
                }
                Change::LoseDaemon => fs::remove_file(dir.join("daemon.sock")).unwrap(),
                Change::Expire => clock.store(DEADLINE, Ordering::Release),
                Change::Disconnect => cli.shutdown(Shutdown::Both).unwrap(),
                _ => (),
            }
            match change {
                Change::Disconnect => (),
                Change::Duplicate => cli.write_all(&[commit; 2]).unwrap(),
                Change::Cancel => cli.write_all(b"X").unwrap(),
                _ => cli.write_all(&[commit]).unwrap(),
            }
            worker.join().unwrap()
        })
    }
}

fn check_claim(launch: keyveil_daemon::Launch) -> io::Result<()> {
    assert_eq!(launch.id, ID);
    assert_eq!(launch.generation, 3);
    assert_eq!(launch.presenter, std::process::id() as i32);
    assert_eq!(launch.terminal, std::process::id() as i32);
    assert_eq!(launch.sid, sid(0)?);
    Ok(())
}

fn authorized_command(authorization: Authorization) -> Option<Command> {
    match authorization {
        Authorization::Held(_) => None,
        Authorization::Launch(command, _, _) => Some(*command),
    }
}

// Exercise the real ready/commit protocol, stopping before any command is spawned.
pub(crate) fn with_prepared(
    cache: bool,
    deadline: u64,
    client: impl FnOnce(&mut UnixStream, &str, &Path),
) -> io::Result<Option<Command>> {
    let fixture = Fixture::system("sudo");
    let dir = fixture.dir.path();
    let daemon = daemon_pid(dir).unwrap();
    let key = scope(cache, ID, daemon, sid(0).unwrap());
    thread::scope(|scope| {
        let (mut service, mut cli) = UnixStream::pair().unwrap();
        cli.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let argv = &fixture.argv;
        let worker = scope.spawn(move || {
            authorize_launch(
                &mut service,
                dir,
                &key,
                daemon,
                |_| Ok(argv.clone()),
                crate::now_ms,
                check_claim,
            )
            .map(authorized_command)
        });
        fixture.send(&mut cli, cache, deadline, ID).unwrap();
        expect(&mut cli, b'R').unwrap();
        client(&mut cli, ID, &fixture.grant);
        worker.join().unwrap()
    })
}

#[test]
fn a_missing_daemon_ends_commit_wait_without_a_client_reply() {
    let result = with_prepared(true, crate::now_ms() + 10_000, |cli, _, grant| {
        fs::remove_file(grant.with_file_name("daemon.sock")).unwrap();
        assert_eq!(cli.read(&mut [0]).unwrap(), 0);
    });
    assert!(result.is_err());
}

#[test]
fn a_silent_client_cannot_renew_the_request_deadline() {
    let deadline = crate::now_ms() + 1_500;
    let result = with_prepared(false, deadline, |cli, _, grant| {
        assert_eq!(cli.read(&mut [0]).unwrap(), 0);
        assert!(crate::now_ms() >= deadline);
        assert_eq!(fs::metadata(grant).unwrap().len(), 0);
    });
    assert!(result.is_err());
}

#[test]
fn revocation_ends_commit_wait_even_if_the_client_stays_silent() {
    for cache in [false, true] {
        let result = with_prepared(cache, crate::now_ms() + 10_000, |cli, _, grant| {
            fs::remove_file(grant).unwrap();
            assert_eq!(cli.read(&mut [0]).unwrap(), 0);
        });
        assert!(result.is_err());
    }
}

#[derive(Clone, Copy, Debug)]
enum Change {
    None,
    Unapproved,
    Arguments,
    Unreadable,
    Retarget,
    ReplaceFile,
    Append,
    Expire,
    Revoke,
    ReplaceGrant,
    LoseDaemon,
    Disconnect,
    Duplicate,
    Cancel,
    AfterCommit(AfterCommit),
}

#[test]
fn a_marker_and_a_matching_request_without_daemon_approval_do_not_authorize_launch() {
    let fixture = Fixture::system("sudo");
    assert!(fixture.attempt(false, Change::Unapproved).is_err());
}

#[test]
fn an_unchanged_user_controlled_target_is_denied_even_after_approval() {
    for cache in [false, true] {
        let fixture = Fixture::new("sudo");
        assert!(fixture.attempt(cache, Change::None).is_err());
    }
}

#[derive(Clone, Copy, Debug)]
enum AfterCommit {
    Revoke,
    ReplaceGrant,
    Expire,
    DisconnectWrite,
    DisconnectBoth,
    Duplicate,
    Cancel,
}

#[test]
fn held_preparation_rejects_changed_revoked_expired_or_disconnected_requests() {
    for cache in [false, true] {
        for verb in ["sudo", "mcp-sudo"] {
            for change in [
                Change::Arguments,
                Change::Unreadable,
                Change::Retarget,
                Change::ReplaceFile,
                Change::Append,
                Change::Expire,
                Change::Revoke,
                Change::ReplaceGrant,
                Change::LoseDaemon,
                Change::Disconnect,
                Change::Duplicate,
                Change::Cancel,
            ] {
                assert!(
                    Fixture::new(verb).request(cache, change, b'H').is_err(),
                    "{verb} cache={cache} {change:?} preserved the session"
                );
            }
        }
    }
}

#[test]
fn service_accepts_a_new_connection_after_hold_but_fails_closed_on_disconnect() {
    for (cache, verb) in [false, true]
        .into_iter()
        .flat_map(|cache| ["sudo", "mcp-sudo"].map(|verb| (cache, verb)))
    {
        let fixture = Fixture::system(verb);
        let path = fixture.dir.path().join("requests.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let daemon = daemon_pid(fixture.dir.path()).unwrap();
        let key = scope(cache, ID, daemon, sid(0).unwrap());
        thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let mut accepted = 0;
                let result = accept_requests(&listener, daemon, cache, |mut socket| {
                    accepted += 1;
                    authorize_launch(
                        &mut socket,
                        fixture.dir.path(),
                        &key,
                        daemon,
                        |_| Ok(fixture.argv.clone()),
                        || NOW,
                        check_claim,
                    )
                    .map(|authorization| match authorization {
                        Authorization::Held(grant) => SessionResult::Held(grant),
                        Authorization::Launch(..) => SessionResult::Finished,
                    })
                });
                (result, accepted)
            });
            let connect = || {
                let socket = UnixStream::connect(&path).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                socket
            };
            let mut first = connect();
            fixture.send(&mut first, cache, DEADLINE, ID).unwrap();
            expect(&mut first, b'R').unwrap();
            hold(&mut first).unwrap();
            drop(first);
            assert_eq!(fs::metadata(&fixture.grant).unwrap().len(), 0);

            let mut second = connect();
            fixture.send(&mut second, cache, DEADLINE, ID).unwrap();
            expect(&mut second, b'R').unwrap();
            second.write_all(b"L").unwrap();
            // The fixture stops at authorization and never invokes sudo.
            assert_eq!(second.read(&mut [0]).unwrap(), 0);
            assert_eq!(fs::read(&fixture.grant).unwrap(), b"L");
            assert!(grant::Grant::open(&fixture.grant).is_err());

            if cache {
                let disconnected = connect();
                disconnected.shutdown(Shutdown::Write).unwrap();
            }
            let (result, accepted) = worker.join().unwrap();
            assert_eq!(accepted, if cache { 3 } else { 2 });
            assert_eq!(result.is_ok(), !cache);
        });
    }
}

#[test]
fn held_uncached_service_exits_when_its_original_grant_is_revoked_or_replaced() {
    for replace in [false, true] {
        let fixture = Fixture::new("sudo");
        let path = fixture.dir.path().join("requests.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let daemon = daemon_pid(fixture.dir.path()).unwrap();
        let (done, completion) = std::sync::mpsc::channel();
        thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let result = accept_requests(&listener, daemon, false, |mut socket| {
                    authorize_launch(
                        &mut socket,
                        fixture.dir.path(),
                        ID,
                        daemon,
                        |_| Ok(fixture.argv.clone()),
                        || NOW,
                        check_claim,
                    )
                    .map(|authorization| match authorization {
                        Authorization::Held(grant) => SessionResult::Held(grant),
                        Authorization::Launch(..) => panic!("held request authorized launch"),
                    })
                });
                done.send(result.is_err()).unwrap();
            });
            let mut cli = UnixStream::connect(&path).unwrap();
            cli.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            fixture.send(&mut cli, false, DEADLINE, ID).unwrap();
            expect(&mut cli, b'R').unwrap();
            hold(&mut cli).unwrap();
            drop(cli);
            fs::remove_file(&fixture.grant).unwrap();
            if replace {
                permit_file(fixture.dir.path());
            }
            let ended = completion.recv_timeout(Duration::from_secs(2));
            if ended.is_err() {
                // Unblock a broken implementation rather than waiting for its idle timeout.
                UnixStream::connect(&path)
                    .unwrap()
                    .shutdown(Shutdown::Write)
                    .unwrap();
            }
            worker.join().unwrap();
            assert!(ended.unwrap(), "held service did not fail closed");
        });
    }
}

impl AfterCommit {
    fn apply(self, fixture: &Fixture, client: &mut UnixStream, clock: &AtomicU64) {
        match self {
            Self::Revoke => fs::remove_file(&fixture.grant).unwrap(),
            Self::ReplaceGrant => {
                fs::remove_file(&fixture.grant).unwrap();
                permit_file(fixture.dir.path());
            }
            Self::Expire => clock.store(DEADLINE, Ordering::Release),
            Self::DisconnectWrite => client.shutdown(Shutdown::Write).unwrap(),
            Self::DisconnectBoth => client.shutdown(Shutdown::Both).unwrap(),
            Self::Duplicate => client.write_all(b"L").unwrap(),
            Self::Cancel => client.write_all(b"X").unwrap(),
        }
    }
}

#[test]
fn revocation_during_final_checks_never_authorizes_or_reuses_a_consumed_permit() {
    for cache in [false, true] {
        for verb in ["sudo", "mcp-sudo"] {
            for action in [
                AfterCommit::Revoke,
                AfterCommit::ReplaceGrant,
                AfterCommit::Expire,
                AfterCommit::DisconnectWrite,
                AfterCommit::DisconnectBoth,
                AfterCommit::Duplicate,
                AfterCommit::Cancel,
            ] {
                let fixture = Fixture::system(verb);
                assert!(
                    fixture.attempt(cache, Change::AfterCommit(action)).is_err(),
                    "{verb} cache={cache} {action:?} authorized a command"
                );
                if !matches!(action, AfterCommit::Revoke | AfterCommit::ReplaceGrant) {
                    assert_eq!(fs::read(&fixture.grant).unwrap(), b"L");
                    assert!(grant::Grant::open(&fixture.grant).is_err());
                }
            }
        }
    }
}

#[test]
fn mismatched_or_expired_requests_never_reach_ready() {
    for (cache, deadline, id) in [
        (true, DEADLINE, ID),
        (false, DEADLINE, "other"),
        (false, NOW, ID),
    ] {
        let f = Fixture::new("sudo");
        let dir = f.dir.path();
        let (mut service, mut cli) = UnixStream::pair().unwrap();
        f.send(&mut cli, cache, deadline, id).unwrap();
        cli.shutdown(Shutdown::Write).unwrap();
        let result = authorize_launch(
            &mut service,
            dir,
            ID,
            daemon_pid(dir).unwrap(),
            |_| Ok(f.argv.clone()),
            || NOW,
            check_claim,
        );
        assert!(result.is_err());
        drop(service);
        assert_eq!(cli.read(&mut [0]).unwrap(), 0);
        assert_eq!(fs::metadata(f.grant).unwrap().len(), 0);
    }
}

#[test]
fn no_command_after_a_change_between_ready_and_commit() {
    for cache in [false, true] {
        for change in [
            Change::Arguments,
            Change::Unreadable,
            Change::Retarget,
            Change::ReplaceFile,
            Change::Append,
            Change::Expire,
            Change::Revoke,
            Change::ReplaceGrant,
            Change::LoseDaemon,
            Change::Disconnect,
            Change::Duplicate,
            Change::Cancel,
        ] {
            for verb in ["sudo", "mcp-sudo"] {
                assert!(
                    Fixture::new(verb).attempt(cache, change).is_err(),
                    "{verb} {change:?}"
                );
            }
        }
    }
}

#[test]
fn a_lost_grant_signals_the_child_before_the_service_exits() {
    const CHILD: &str = "KEYVEIL_TEST_WAIT_FOR_TERM";
    if env::var_os(CHILD).is_some() {
        thread::sleep(Duration::from_secs(5));
        return;
    }
    for cause in ["revoked", "disconnected", "expired", "ack-failed"] {
        let dir = tempfile::tempdir().unwrap();
        let permit = permit_file(dir.path());
        let mut grant = grant::Grant::open(&permit).unwrap();
        grant.claim().unwrap();
        let (mut socket, peer) = UnixStream::pair().unwrap();
        socket.set_nonblocking(true).unwrap();
        let mut start = Instant::now();
        match cause {
            "revoked" => fs::remove_file(permit).unwrap(),
            "disconnected" => peer.shutdown(Shutdown::Write).unwrap(),
            "expired" => start -= LIMIT,
            "ack-failed" => drop(peer),
            _ => unreachable!(),
        }
        let mut child = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "session::boundary::a_lost_grant_signals_the_child_before_the_service_exits",
            ])
            .env(CHILD, "1")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let (mut display, _ui) = UnixStream::pair().unwrap();
        display.set_nonblocking(true).unwrap();
        let result = wait_for_sudo(
            &mut socket,
            &grant,
            &mut child,
            start,
            &mut display,
            u64::MAX,
        );
        let until = Instant::now() + Duration::from_secs(1);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= until {
                child.kill().unwrap();
                break child.wait().unwrap();
            }
            thread::sleep(Duration::from_millis(10));
        };
        assert!(result.is_err(), "{cause}");
        assert_eq!(status.signal(), Some(libc::SIGTERM), "{cause}");
    }
}

fn literal_child() {
    assert_eq!(
        env::current_dir().unwrap().as_os_str(),
        env::var_os("KEYVEIL_P8_PROBE_CWD").unwrap()
    );
    let literal = env::args()
        .skip_while(|s| s != "--")
        .skip(1)
        .collect::<Vec<_>>();
    assert_eq!(literal, ["", "a\nb", "\"", "$HOME", ""]);
    println!("{MARKER}");
}

#[test]
fn only_the_verified_arguments_reach_the_test_process_once() {
    if env::var_os("KEYVEIL_P8_PROBE_CWD").is_some() {
        return literal_child();
    }
    for (cache, verb) in [false, true]
        .into_iter()
        .flat_map(|cache| ["sudo", "mcp-sudo"].map(|verb| (cache, verb)))
    {
        let fixture = Fixture::system(verb);
        let inv = parse_invocation(&fixture.argv, env::current_dir().unwrap()).unwrap();
        let identity = keyveil_agent::identify(&[], None, None, None);
        let view = crate::display::agent(&inv, &identity, cache, Default::default());
        let cmd = fixture.attempt(cache, Change::None).unwrap();
        let rendered = cmd
            .get_args()
            .map(|arg| format!("{arg:?}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(view.command, format!("sudo {rendered}"));
        assert_eq!(view.details, "test");
        assert_eq!(cmd.get_program(), Program::Sudo.path());
        let mut args = cmd.get_args();
        if !cache {
            assert_eq!(args.next().unwrap(), "-k");
        }
        assert_eq!(args.next().unwrap(), "-A");
        assert_eq!(args.next().unwrap(), "--");
        let target = args.next().unwrap();
        assert_eq!(target, "/bin/sh");
        // Execute only our non-privileged test binary, never the sudo wrapper.
        let output = Command::new(env::current_exe().unwrap())
            .args(args)
            .env("KEYVEIL_P8_PROBE_CWD", env::current_dir().unwrap())
            .current_dir(cmd.get_current_dir().unwrap())
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout)
                .unwrap()
                .matches(MARKER)
                .count(),
            1
        );
        assert!(grant::Grant::open(&fixture.grant).is_err());
    }
}
