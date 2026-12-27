use super::*;
use keyveil_core::Notifications;

#[derive(Default)]
pub(super) struct Runtime {
    pub allow_sudo_cache: bool,
    pub level: Level,
    path: Option<PathBuf>,
    watch: Option<WaitingFile>,
    openpgp: Option<openpgp::Detector>,
    revision: u64,
    notifications: Notifications,
    relay: OpenPgpRelay,
}

#[derive(Default)]
struct OpenPgpRelay {
    watchers: std::collections::HashMap<u64, Instant>,
    waiting: Option<Option<u64>>,
}

impl OpenPgpRelay {
    fn poll(&mut self, owner: u64, now: Instant) -> Event {
        self.watchers.insert(owner, now);
        if self.waiting == Some(Some(owner)) {
            Event::OpenPgpWaiting
        } else {
            Event::Idle
        }
    }

    fn update(&mut self, waiting: bool, now: Instant) -> bool {
        self.watchers
            .retain(|_, seen| now.duration_since(*seen) < Duration::from_secs(2));
        if !waiting {
            self.waiting = None;
        } else if self.waiting.is_none() {
            let owner = if self.watchers.len() == 1 {
                self.watchers.keys().next().copied()
            } else {
                None
            };
            self.waiting = Some(owner);
        }
        matches!(self.waiting, Some(Some(_)))
    }
}

pub(super) fn watch_openpgp(
    mut stream: UnixStream,
    owner: u64,
    manager: &Mutex<Manager>,
    runtime: &Mutex<Runtime>,
) -> io::Result<()> {
    let result = (|| {
        let mut reader = BufReader::new(stream.try_clone()?);
        loop {
            let locked = lock(manager)?.is_locked();
            let event = {
                let mut runtime = lock(runtime)?;
                if locked || runtime.openpgp.is_none() {
                    runtime.relay.watchers.remove(&owner);
                    Event::Rejected
                } else {
                    runtime.relay.poll(owner, Instant::now())
                }
            };
            serde_json::to_writer(&mut stream, &event)?;
            stream.write_all(b"\n")?;
            if event == Event::Rejected {
                return Ok(());
            }
            let command: Command = serde_json::from_slice(&read_frame(&mut reader)?)?;
            if !matches!(command, Command::WatchOpenPgp) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
        }
    })();
    lock(runtime)?.relay.watchers.remove(&owner);
    result
}

impl Runtime {
    pub fn apply(&mut self, config: Config) -> io::Result<()> {
        let path = config.touch.waiting_file;
        if path != self.path || (path.is_some() && self.watch.is_none()) {
            self.watch = path.as_deref().map(WaitingFile::watch).transpose()?;
            self.path = path;
            self.revision = self.revision.wrapping_add(1);
        }
        if config.touch.openpgp_detector {
            self.openpgp.get_or_insert_default();
        } else {
            self.openpgp = None;
            self.relay = OpenPgpRelay::default();
        }
        self.level = config.logging.level;
        self.allow_sudo_cache = config.agent_sudo.use_auth_cache;
        self.notifications = config.notifications;
        Ok(())
    }
}

pub(super) fn status(
    mut stream: UnixStream,
    manager: &Mutex<Manager>,
    owner: u64,
    watch: bool,
) -> io::Result<()> {
    let rx = lock(manager)?.subscribe(owner, now());
    loop {
        drop(lock(manager)?);
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(value) => {
                serde_json::to_writer(&mut stream, &value)?;
                stream.write_all(b"\n")?;
                if !watch {
                    return Ok(());
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                // No requests are accepted on this read-only connection.
                use rustix::event::{PollFd, PollFlags, Timespec, poll};
                let mut fds = [PollFd::new(&stream, PollFlags::IN)];
                if !matches!(poll(&mut fds, Some(&Timespec::default())), Ok(0)) {
                    return Ok(());
                }
            }
        }
    }
}

fn observe_waiting(waiting: &mut bool, events: Vec<TouchEvent>) -> bool {
    let mut ended = false;
    for event in events {
        match event {
            TouchEvent::Waiting => {
                *waiting = true;
                ended = false;
            }
            TouchEvent::Ended => {
                ended = *waiting;
                *waiting = false;
            }
            _ => (),
        }
    }
    ended
}

pub(super) fn notifications(
    runtime: Arc<Mutex<Runtime>>,
    manager: Arc<Mutex<Manager>>,
    executable: PathBuf,
) -> io::Result<()> {
    use reminders::{Inputs, Output, Policy, ReminderTracker};
    let mut notification = Notification(None);
    let mut card_notification = Notification(None);
    let detector_socket = keyveil_daemon::runtime_dir()
        .map(|dir| dir.with_file_name("yubikey-touch-detector.socket"))
        .ok();
    let output = Output::default();
    let mut settings = Notifications::default();
    let mut tracker = ReminderTracker::new(Policy::default());
    let mut waiting = false;
    let mut generation = lock(&manager)?.lock_generation();
    let mut revision = lock(&runtime)?.revision;
    let mut next_scan = Instant::now();
    let mut connected = false;
    loop {
        let mut ended = false;
        let config = {
            let mut r = lock(&runtime)?;
            if r.revision != revision {
                revision = r.revision;
                waiting = false;
            }
            if let Some(watch) = &r.watch {
                match watch.drain() {
                    Ok(events) => {
                        ended = observe_waiting(&mut waiting, events);
                    }
                    Err(_) => {
                        waiting = false;
                        ended = false;
                        r.watch = None;
                    }
                }
            }
            r.notifications
        };
        if config != settings {
            settings = config;
            let seconds = |n: std::num::NonZeroU32| Duration::from_secs(n.get().into());
            tracker = ReminderTracker::new(Policy {
                waiting_after: config.waiting_after_seconds.map(seconds),
                key_left_after: config.key_left_after_seconds.map(seconds),
            });
            next_scan = Instant::now();
        }
        if config.key_left_after_seconds.is_some() && Instant::now() >= next_scan {
            connected = keyveil_core::usb::yubikey::connected_count().is_ok_and(|n| n > 0);
            next_scan = Instant::now() + Duration::from_secs(1);
        }
        let (locked, current) = {
            let m = lock(&manager)?;
            (
                m.is_locked() || generation != m.lock_generation(),
                m.lock_generation(),
            )
        };
        generation = current;
        if locked {
            ended = false;
            waiting = false;
        }
        let card_waiting = {
            let mut runtime = lock(&runtime)?;
            if locked {
                runtime.relay = OpenPgpRelay::default();
            }
            let waiting = match (&mut runtime.openpgp, &detector_socket) {
                (Some(detector), Some(path)) => detector.waiting(path, Instant::now(), locked),
                _ => false,
            };
            let relayed = runtime.relay.update(waiting, Instant::now());
            waiting && !relayed
        };
        output.update_configured(
            tracker.update(
                Inputs {
                    waiting,
                    locked,
                    key_connected: connected,
                },
                Instant::now(),
            ),
            config,
        );
        if ended {
            notification.finish_waiting();
        }
        if notification.update(waiting, &executable, &[]).is_err() {
            waiting = false;
        }
        let _ = card_notification.update(card_waiting, &executable, &["--openpgp"]);
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn watch_protocol_stops_on_lock_and_cleans_up_the_connection() {
        let manager = Mutex::new(Manager::default());
        let runtime = Mutex::new(Runtime {
            openpgp: Some(openpgp::Detector::default()),
            ..Runtime::default()
        });
        let (server, client) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| watch_openpgp(server, 42, &manager, &runtime));
            let mut client = BufReader::new(client);
            let event: Event = serde_json::from_slice(&read_frame(&mut client).unwrap()).unwrap();
            assert_eq!(event, Event::Idle);
            assert!(runtime.lock().unwrap().relay.update(true, Instant::now()));
            writeln!(
                client.get_mut(),
                "{}",
                serde_json::to_string(&Command::WatchOpenPgp).unwrap()
            )
            .unwrap();
            let event: Event = serde_json::from_slice(&read_frame(&mut client).unwrap()).unwrap();
            assert_eq!(event, Event::OpenPgpWaiting);
            manager.lock().unwrap().set_locked(true);
            writeln!(
                client.get_mut(),
                "{}",
                serde_json::to_string(&Command::WatchOpenPgp).unwrap()
            )
            .unwrap();
            let event: Event = serde_json::from_slice(&read_frame(&mut client).unwrap()).unwrap();
            assert_eq!(event, Event::Rejected);
            worker.join().unwrap().unwrap();
        });
        assert!(runtime.lock().unwrap().relay.watchers.is_empty());
    }

    #[test]
    fn relay_claims_only_the_single_watcher_present_when_waiting_starts() {
        let now = Instant::now();
        let mut relay = OpenPgpRelay::default();
        assert_eq!(relay.poll(1, now), Event::Idle);
        assert!(relay.update(true, now));
        assert_eq!(relay.poll(1, now), Event::OpenPgpWaiting);
        assert_eq!(relay.poll(2, now), Event::Idle);
        assert!(relay.update(true, now));
        assert!(!relay.update(false, now));
        assert!(!relay.update(true, now));
        assert_eq!(relay.poll(1, now), Event::Idle);
        relay.watchers.remove(&2);
        assert!(!relay.update(true, now));
        relay.update(false, now);
        assert!(relay.update(true, now));
    }

    #[test]
    fn relay_does_not_reassign_existing_or_stale_waits() {
        let now = Instant::now();
        let mut relay = OpenPgpRelay::default();
        assert!(!relay.update(true, now));
        relay.poll(1, now);
        assert!(!relay.update(true, now));
        relay.update(false, now);
        assert!(!relay.update(true, now + Duration::from_secs(3)));
        assert_eq!(relay.poll(1, now + Duration::from_secs(3)), Event::Idle);
    }
    #[test]
    fn waiting_completion_requires_an_observed_wait() {
        let mut waiting = false;
        assert!(!observe_waiting(&mut waiting, vec![TouchEvent::Ended]));
        assert!(!observe_waiting(&mut waiting, vec![TouchEvent::Waiting]));
        assert!(waiting);
        assert!(observe_waiting(&mut waiting, vec![TouchEvent::Ended]));
        assert!(!waiting);
        assert!(!observe_waiting(
            &mut waiting,
            vec![TouchEvent::Waiting, TouchEvent::Ended, TouchEvent::Waiting]
        ));
        assert!(waiting);
    }
    #[test]
    fn failed_watch_replacement_preserves_settings() {
        let mut runtime = Runtime::default();
        let mut config = Config::default();
        config.logging.level = Level::Off;
        runtime.apply(config).unwrap();
        let mut invalid = Config::default();
        invalid.touch.waiting_file = Some("/".into());
        assert!(runtime.apply(invalid).is_err());
        assert_eq!(runtime.level, Level::Off);
        assert_eq!(runtime.revision, 0);
    }
}
