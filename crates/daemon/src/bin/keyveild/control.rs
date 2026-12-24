use super::*;
use keyveil_core::Notifications;

#[derive(Default)]
pub(super) struct Runtime {
    pub level: Level,
    path: Option<PathBuf>,
    watch: Option<WaitingFile>,
    openpgp: Option<openpgp::Detector>,
    revision: u64,
    notifications: Notifications,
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
        }
        self.level = config.logging.level;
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
    let rx = manager.lock().unwrap().subscribe(owner, now());
    loop {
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
                let mut fd = libc::pollfd {
                    fd: stream.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                if unsafe { libc::poll(&mut fd, 1, 0) } != 0 {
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
) {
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
    let mut generation = manager.lock().unwrap().lock_generation();
    let mut revision = runtime.lock().unwrap().revision;
    let mut next_scan = Instant::now();
    let mut connected = false;
    loop {
        let mut ended = false;
        let config = {
            let mut r = runtime.lock().unwrap();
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
            let m = manager.lock().unwrap();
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
        let card_waiting = match (&mut runtime.lock().unwrap().openpgp, &detector_socket) {
            (Some(detector), Some(path)) => detector.waiting(path, Instant::now(), locked),
            _ => false,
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
