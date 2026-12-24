#[path = "keyveild/bus.rs"]
mod bus;
#[path = "keyveild/control.rs"]
mod control;
#[path = "keyveild/openpgp.rs"]
mod openpgp;
#[path = "keyveild/reminders.rs"]
mod reminders;
#[path = "keyveild/session.rs"]
mod session;
#[path = "keyveild/sudo_guard.rs"]
mod sudo_guard;
#[path = "keyveild/upgrade.rs"]
mod upgrade;
use keyveil_core::{Config, Diagnostic, Level, diagnose};
use keyveil_daemon::{Command, Event, Manager, TouchEvent, WaitingFile, read_frame};
use std::{
    fs,
    io::{self, BufReader, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{MetadataExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::PathBuf,
    process::{Child, Command as Process, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut _ as *mut _,
            &mut len,
        )
    };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(cred.uid)
    }
}
fn session_unlocked() -> bool {
    keyveil_daemon::logind::session_active() == Some(true)
}
fn serve(
    mut stream: UnixStream,
    manager: Arc<Mutex<Manager>>,
    owner: u64,
    runtime: Arc<Mutex<control::Runtime>>,
) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let started = Instant::now();
    let mut previous = Event::Idle;
    let mut sudo_guard = sudo_guard::SudoGuard::default();
    let mut first = true;
    loop {
        let bytes = read_frame(&mut reader)?;
        let command: Command = serde_json::from_slice(&bytes)?;
        if first {
            first = false;
            match command {
                Command::WatchOpenPgp => {
                    return control::watch_openpgp(stream, owner, &manager, &runtime);
                }
                Command::Status { watch } => {
                    return control::status(stream, &manager, owner, watch);
                }
                Command::Focus => {
                    let event = manager
                        .lock()
                        .unwrap()
                        .command(owner, Command::Focus, now());
                    serde_json::to_writer(&mut stream, &event)?;
                    return stream.write_all(b"\n");
                }
                Command::Reload => {
                    let result =
                        Config::load().and_then(|config| runtime.lock().unwrap().apply(config));
                    let event = if result.is_ok() {
                        Event::Reloaded
                    } else {
                        Event::Rejected
                    };
                    serde_json::to_writer(&mut stream, &event)?;
                    return stream.write_all(b"\n");
                }
                _ => (),
            }
        }
        let release = matches!(
            command,
            Command::Release { .. } | Command::FinishInteraction { .. }
        );
        let (event, revocation) = {
            let mut manager = manager.lock().unwrap();
            let event = if matches!(command, Command::Request { .. })
                && !upgrade::accepting_requests(&stream)?
            {
                Event::Rejected
            } else {
                manager.command(owner, command.clone(), now())
            };
            (event, manager.revocation_reason(owner))
        };
        sudo_guard.observe(&command, &event)?;
        if let Some(diagnostic) = transition_log(&previous, &event, release, revocation) {
            diagnose(
                runtime.lock().unwrap().level,
                owner,
                diagnostic,
                started.elapsed().as_millis() as u64,
            );
        }
        previous = event.clone();
        serde_json::to_writer(&mut stream, &event)?;
        stream.write_all(b"\n")?;
    }
}
fn runtime_dir() -> io::Result<PathBuf> {
    let dir = keyveil_daemon::runtime_dir()?;
    let root = dir.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
        return Err(io::Error::other("unsafe runtime directory"));
    }
    match fs::create_dir(&dir) {
        Ok(()) => fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e),
    }
    let meta = fs::symlink_metadata(&dir)?;
    if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
        return Err(io::Error::other("unsafe socket directory"));
    }
    Ok(dir)
}
struct SocketGuard(PathBuf);
impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    if let Some(action) = args.next() {
        if action == "--restart-when-idle"
            && let Some(pid) = args.next().and_then(|s| s.to_str()?.parse::<u32>().ok())
            && pid != 0
            && args.next().is_none()
        {
            return upgrade::run(pid);
        }
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let config = Config::load()?;
    let runtime = Arc::new(Mutex::new(control::Runtime::default()));
    runtime.lock().unwrap().apply(config)?;
    let socket = runtime_dir()?.join("daemon.sock");
    // An existing socket is never removed automatically. This prevents stealing a live endpoint.
    let listener = UnixListener::bind(&socket)?;
    let _guard = SocketGuard(socket.clone());
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
    let manager = Arc::new(Mutex::new(Manager::default()));
    session::start(manager.clone());
    bus::start(manager.clone());
    {
        let runtime = runtime.clone();
        let manager = manager.clone();
        let executable = std::env::current_exe()?.with_file_name("keyveil");
        std::thread::spawn(move || control::notifications(runtime, manager, executable));
    }
    let sequence = AtomicU64::new(1);
    for incoming in listener.incoming() {
        let stream = incoming?;
        if peer_uid(&stream)? != unsafe { libc::geteuid() } {
            continue;
        }
        let owner = sequence.fetch_add(1, Ordering::Relaxed);
        let runtime = runtime.clone();
        let manager = manager.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            let _ = serve(stream, manager.clone(), owner, runtime.clone());
            manager.lock().unwrap().disconnect(owner);
            diagnose(
                runtime.lock().unwrap().level,
                owner,
                Diagnostic::Disconnected,
                started.elapsed().as_millis() as u64,
            );
        });
    }
    Ok(())
}

fn transition_log(
    previous: &Event,
    event: &Event,
    release: bool,
    revocation: Option<keyveil_daemon::RevocationReason>,
) -> Option<Diagnostic> {
    if previous == event {
        return None;
    }
    match event {
        Event::Granted { id } if matches!(previous, Event::Focus { id: old } if old == id) => None,
        Event::Granted { .. } => Some(Diagnostic::Granted),
        Event::Rejected => Some(Diagnostic::Rejected),
        Event::Revoked { .. } => revocation.map(|reason| match reason {
            keyveil_daemon::RevocationReason::Cancelled => Diagnostic::Cancelled,
            keyveil_daemon::RevocationReason::Expired => Diagnostic::Expired,
            keyveil_daemon::RevocationReason::Locked => Diagnostic::Locked,
        }),
        Event::Idle if release => Some(Diagnostic::Released),
        _ => None,
    }
}
struct Notification(Option<Child>);
impl Notification {
    fn retire(&mut self, finished: bool) {
        if let Some(mut child) = self.0.take() {
            if finished && let Some(input) = child.stdin.as_mut() {
                let _ = input.write_all(b"ended\n");
            }
            drop(child.stdin.take());
            // Reap off the monitor thread so new waits and lock changes remain responsive.
            std::thread::spawn(move || {
                for _ in 0..150 {
                    if child.try_wait().ok().flatten().is_some() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                let _ = child.kill();
                let _ = child.wait();
            });
        }
    }
    fn stop(&mut self) {
        self.retire(false);
    }
    fn finish_waiting(&mut self) {
        self.retire(true);
    }
    fn update(
        &mut self,
        waiting: bool,
        executable: &std::path::Path,
        args: &[&str],
    ) -> io::Result<()> {
        if !waiting {
            self.stop();
        } else if self.0.is_none() {
            self.0 = Some(
                Process::new(executable)
                    .arg("notify")
                    .args(args)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()?,
            );
        }
        Ok(())
    }
}
impl Drop for Notification {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyveil_daemon::{Client, Event, Kind};
    #[test]
    fn status_connection_cannot_request_focus() {
        let (mut client, server) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let manager = Arc::new(Mutex::new(Manager::default()));
        manager.lock().unwrap().command(
            1,
            Command::Request {
                id: "active".into(),
                kind: Kind::Notification,
                deadline_ms: now() + 10000,
            },
            now(),
        );
        let shared = manager.clone();
        let worker = std::thread::spawn(move || {
            let _ = serve(server, shared, 2, Arc::default());
        });
        serde_json::to_writer(&mut client, &Command::Status { watch: true }).unwrap();
        client.write_all(b"\n").unwrap();
        let mut reader = BufReader::new(client.try_clone().unwrap());
        read_frame(&mut reader).unwrap();
        serde_json::to_writer(&mut client, &Command::Focus).unwrap();
        client.write_all(b"\n").unwrap();
        worker.join().unwrap();
        assert_eq!(
            manager.lock().unwrap().command(1, Command::Poll, now()),
            Event::Granted {
                id: "active".into()
            }
        );
    }
    #[test]
    fn expiration_is_logged_as_expired() {
        let mut manager = Manager::default();
        let granted = manager.command(
            1,
            Command::Request {
                id: "a".into(),
                kind: keyveil_daemon::Kind::Notification,
                deadline_ms: 100,
            },
            0,
        );
        let revoked = manager.command(1, Command::Poll, 100);
        assert!(matches!(
            transition_log(&granted, &revoked, false, manager.revocation_reason(1)),
            Some(Diagnostic::Expired)
        ));
    }
    #[test]
    fn lock_and_user_cancellation_keep_their_first_cause() {
        for locked in [false, true] {
            let mut manager = Manager::default();
            let granted = manager.command(
                1,
                Command::Request {
                    id: "a".into(),
                    kind: keyveil_daemon::Kind::Notification,
                    deadline_ms: 100,
                },
                0,
            );
            if locked {
                manager.set_locked(true);
            } else {
                manager.command(1, Command::Cancel { id: "a".into() }, 10);
            }
            let revoked = manager.command(1, Command::Poll, 100);
            let diagnostic =
                transition_log(&granted, &revoked, false, manager.revocation_reason(1));
            if locked {
                assert!(matches!(diagnostic, Some(Diagnostic::Locked)));
            } else {
                assert!(matches!(diagnostic, Some(Diagnostic::Cancelled)));
            }
            assert!(manager.revocation_reason(2).is_none());
            assert!(
                transition_log(&revoked, &revoked, false, manager.revocation_reason(1)).is_none()
            );
        }
    }
    #[test]
    fn polling_does_not_duplicate_diagnostics_or_release_queued_requests() {
        assert!(
            transition_log(
                &Event::Focus { id: "a".into() },
                &Event::Granted { id: "a".into() },
                false,
                None
            )
            .is_none()
        );
        assert!(
            transition_log(
                &Event::Granted { id: "a".into() },
                &Event::Granted { id: "a".into() },
                false,
                None
            )
            .is_none()
        );
        assert!(transition_log(&Event::Idle, &Event::Queued, false, None).is_none());
        assert!(matches!(
            transition_log(&Event::Granted { id: "a".into() }, &Event::Idle, true, None),
            Some(Diagnostic::Released)
        ));
    }
    #[test]
    fn notification_stops_its_nonprivileged_child_on_eof() {
        let child = Process::new("cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut notification = Notification(Some(child));
        notification
            .update(false, std::path::Path::new("unused"), &[])
            .unwrap();
        assert!(notification.0.is_none());
    }
    #[test]
    fn waiting_completion_sends_end_before_reaping() {
        let (reader, writer) = std::io::pipe().unwrap();
        let child = Process::new("cat")
            .stdin(Stdio::piped())
            .stdout(writer)
            .spawn()
            .unwrap();
        let mut notification = Notification(Some(child));
        notification.finish_waiting();
        assert!(notification.0.is_none());
        let mut frame = String::new();
        std::io::Read::read_to_string(&mut { reader }, &mut frame).unwrap();
        assert_eq!(frame, "ended\n");
    }
    #[test]
    fn socket_roundtrip_and_disconnect_releases_lease() {
        let path =
            std::env::temp_dir().join(format!("keyveil-daemon-test-{}.sock", std::process::id()));
        let listener = UnixListener::bind(&path).unwrap();
        let _guard = SocketGuard(path.clone());
        let manager = Arc::new(Mutex::new(Manager::default()));
        let server_manager = manager.clone();
        let thread = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            assert_eq!(peer_uid(&stream).unwrap(), unsafe { libc::geteuid() });
            let _ = serve(stream, server_manager.clone(), 1, Arc::default());
            server_manager.lock().unwrap().disconnect(1);
        });
        let mut client = Client::connect(&path).unwrap();
        assert_eq!(
            client
                .send(&Command::Request {
                    id: "test".into(),
                    kind: Kind::AgentSudo,
                    deadline_ms: now() + 10000
                })
                .unwrap(),
            Event::Granted { id: "test".into() }
        );
        drop(client);
        thread.join().unwrap();
        assert_eq!(
            manager.lock().unwrap().command(1, Command::Poll, now()),
            Event::Idle
        );
    }
}
