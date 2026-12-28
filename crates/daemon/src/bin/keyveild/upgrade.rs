//! The replacement package runs this job outside the daemon's unit. Waiting in
//! ExecReload itself would block the very activation that owns the display.
use keyveil_core::host::Program;
use keyveil_daemon::{State, Status, StatusClient};
use rustix::net::sockopt::socket_peercred;
use std::{fs::File, io, os::unix::net::UnixStream, path::Path};

// Called under the manager mutex, which also serializes the final status snapshot.
pub(super) fn accepting_requests(stream: &UnixStream) -> io::Result<bool> {
    let addr = stream.local_addr()?;
    let dir = addr
        .as_pathname()
        .and_then(Path::parent)
        .ok_or(io::ErrorKind::InvalidInput)?;
    match File::open(dir)?.try_lock_shared() {
        Ok(()) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

pub(super) fn run(pid: u32) -> io::Result<()> {
    when_idle(&super::runtime_dir()?, MainPid::running(pid), || {
        let result = Program::Systemctl
            .command()
            .args(["--user", "try-restart", "keyveild.service"])
            .status()?;
        if result.success() {
            Ok(())
        } else {
            Err(io::Error::other("keyveild restart failed"))
        }
    })
}

fn idle(status: Status) -> bool {
    // Locked hides the owner of a revoked lease until the session unlocks.
    status.state == State::Idle && status.queued == 0
}

fn peer(client: &StatusClient) -> io::Result<u32> {
    Ok(socket_peercred(client.shutdown_handle()?)?
        .pid
        .as_raw_nonzero()
        .get() as u32)
}

enum MainPid {
    Daemon(u32),
    AppImage(u32),
}

impl MainPid {
    fn running(pid: u32) -> Self {
        use std::os::unix::fs::FileExt;
        // The new package may differ from the running service. Check the
        // Type 2 AppImage marker in the running ELF, even after replacement.
        let mut marker = [0; 3];
        if File::open(format!("/proc/{pid}/exe"))
            .and_then(|exe| exe.read_exact_at(&mut marker, 8))
            .is_ok()
            && marker == *b"AI\x02"
        {
            Self::AppImage(pid)
        } else {
            Self::Daemon(pid)
        }
    }

    fn matches(&self, daemon: u32) -> bool {
        match *self {
            Self::Daemon(pid) => daemon == pid,
            // Extract-and-run keeps the AppImage runtime alive as the service's
            // main process. Only its direct child may own the daemon socket.
            Self::AppImage(pid) => std::fs::read_to_string(format!("/proc/{daemon}/status"))
                .is_ok_and(|status| {
                    status
                        .lines()
                        .find_map(|line| line.strip_prefix("PPid:"))
                        .and_then(|parent| parent.trim().parse::<u32>().ok())
                        == Some(pid)
                }),
        }
    }
}

fn when_idle(
    dir: &Path,
    main: MainPid,
    restart: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let socket = dir.join("daemon.sock");
    let mut watch = StatusClient::connect(&socket, true)?;
    let pid = peer(&watch)?;
    if !main.matches(pid) {
        return Ok(());
    }
    loop {
        if !idle(watch.read()?) {
            continue;
        }
        // A queued snapshot can already be stale. Exclude new grants only for
        // the final check and restart, never while waiting for a display.
        let admission = File::open(dir)?;
        admission.lock()?;
        let mut current = StatusClient::connect(&socket, false)?;
        if peer(&current)? != pid || !main.matches(pid) {
            return Ok(());
        }
        if idle(current.read()?) {
            return restart();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Command, Event, Manager, now, serve};
    use super::MainPid;
    use keyveil_daemon::{Client, Kind};
    use std::{
        fs,
        os::unix::net::UnixListener,
        path::PathBuf,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        thread,
        time::Duration,
    };

    struct Server {
        dir: PathBuf,
        manager: Arc<Mutex<Manager>>,
        stopping: Arc<AtomicBool>,
        listener: Option<thread::JoinHandle<()>>,
    }

    impl Server {
        fn start() -> Self {
            let dir = std::env::temp_dir().join(keyveil_daemon::new_request_id().unwrap());
            fs::create_dir(&dir).unwrap();
            let listener = UnixListener::bind(dir.join("daemon.sock")).unwrap();
            let manager = Arc::new(Mutex::new(Manager::default()));
            let shared = manager.clone();
            let stopping = Arc::new(AtomicBool::new(false));
            let stop = stopping.clone();
            let listener = thread::spawn(move || {
                for owner in 10.. {
                    let (stream, _) = listener.accept().unwrap();
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let manager = shared.clone();
                    thread::spawn(move || {
                        let _ = serve(stream, manager.clone(), owner, Arc::default());
                        manager.lock().unwrap().disconnect(owner);
                    });
                }
            });
            Self {
                dir,
                manager,
                stopping,
                listener: Some(listener),
            }
        }

        fn client(&self) -> Client {
            Client::connect(&self.dir.join("daemon.sock")).unwrap()
        }

        fn display(&self) -> Client {
            let mut client = self.client();
            assert_eq!(
                client
                    .send(&Command::Request {
                        id: "switch".into(),
                        // This test client is not an installed local presenter.
                        kind: Kind::SshSudo,
                        deadline_ms: now() + 120_000,
                    })
                    .unwrap(),
                Event::Granted {
                    id: "switch".into()
                }
            );
            client
        }

        fn update(&self) -> mpsc::Receiver<()> {
            let dir = self.dir.clone();
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                super::when_idle(&dir, MainPid::running(std::process::id()), || {
                    tx.send(()).unwrap();
                    Ok(())
                })
                .unwrap()
            });
            rx
        }
    }

    fn assert_waiting(restarted: &mpsc::Receiver<()>) {
        assert_eq!(
            restarted.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.stopping.store(true, Ordering::Release);
            let _ = self.client();
            self.listener.take().unwrap().join().unwrap();
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn upgrade_excludes_new_requests_only_while_restarting() {
        let server = Server::start();
        let mut display = server.client();
        let request = Command::Request {
            id: "later".into(),
            kind: Kind::Notification,
            deadline_ms: now() + 60_000,
        };
        super::when_idle(&server.dir, MainPid::running(std::process::id()), || {
            assert_eq!(display.send(&request).unwrap(), Event::Rejected);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            display.send(&request).unwrap(),
            Event::Granted { id: "later".into() }
        );
    }

    #[test]
    fn appimage_reload_recognizes_the_daemon_child_of_the_runtime() {
        let server = Server::start();
        let parent = rustix::process::getppid().unwrap().as_raw_nonzero().get() as u32;
        let mut restarted = false;
        super::when_idle(&server.dir, MainPid::AppImage(parent), || {
            restarted = true;
            Ok(())
        })
        .unwrap();
        assert!(restarted);
    }

    #[test]
    fn obsolete_job_does_not_restart_a_replacement_daemon() {
        let server = Server::start();
        let parent = rustix::process::getppid().unwrap().as_raw_nonzero().get() as u32;
        for stale in [MainPid::Daemon(parent), MainPid::AppImage(parent + 1)] {
            super::when_idle(&server.dir, stale, || panic!("the original daemon is gone")).unwrap();
        }
    }

    #[test]
    fn lock_does_not_hide_an_unreleased_display_from_the_update() {
        let server = Server::start();
        let mut display = server.display();
        server.manager.lock().unwrap().set_locked(true);
        let restarted = server.update();
        assert_waiting(&restarted);
        server.manager.lock().unwrap().set_locked(false);
        assert_eq!(
            display.send(&Command::Poll).unwrap(),
            Event::Revoked {
                id: "switch".into()
            }
        );
        assert_waiting(&restarted);
        drop(display);
        restarted.recv_timeout(Duration::from_secs(2)).unwrap();
    }

    #[test]
    fn update_waits_for_an_admitted_local_sudo_to_disconnect() {
        let server = Server::start();
        let id = keyveil_daemon::new_request_id().unwrap();
        assert_eq!(
            server.manager.lock().unwrap().command(
                1,
                Command::Request {
                    id: id.clone(),
                    kind: Kind::AgentSudo,
                    deadline_ms: now() + 120_000,
                },
                now(),
            ),
            Event::Granted { id }
        );
        let restarted = server.update();
        assert_waiting(&restarted);
        server.manager.lock().unwrap().disconnect(1);
        restarted.recv_timeout(Duration::from_secs(2)).unwrap();
    }

    #[test]
    fn update_waits_for_the_display_to_release_after_execution() {
        let server = Server::start();
        let mut display = server.display();
        let restarted = server.update();
        assert_waiting(&restarted);
        assert_eq!(
            display.send(&Command::Poll).unwrap(),
            Event::Granted {
                id: "switch".into()
            }
        );
        assert_eq!(
            display
                .send(&Command::Release {
                    id: "switch".into()
                })
                .unwrap(),
            Event::Idle
        );
        restarted.recv_timeout(Duration::from_secs(2)).unwrap();
    }

    #[test]
    fn update_waits_through_promotion_of_a_queued_display() {
        let server = Server::start();
        let mut display = server.display();
        let mut next = server.client();
        let restarted = server.update();
        assert_eq!(
            next.send(&Command::Request {
                id: "next".into(),
                kind: Kind::Interaction,
                deadline_ms: now() + 60_000,
            })
            .unwrap(),
            Event::Queued
        );
        assert_eq!(
            display
                .send(&Command::Release {
                    id: "switch".into()
                })
                .unwrap(),
            Event::Idle
        );
        assert_waiting(&restarted);
        assert_eq!(
            next.send(&Command::Poll).unwrap(),
            Event::Granted { id: "next".into() }
        );
        drop(next);
        restarted.recv_timeout(Duration::from_secs(2)).unwrap();
    }
}
