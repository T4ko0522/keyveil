use super::State;
use std::{
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Pending {
    state: State,
    stopped: bool,
}
pub struct Output {
    shared: Arc<(Mutex<Pending>, Condvar)>,
}
impl Default for Output {
    fn default() -> Self {
        let mut desktop = Desktop::new(keyveil_core::japanese());
        Self::spawn(move |state| desktop.update(state))
    }
}
impl Output {
    fn spawn(mut send: impl FnMut(State) -> bool + Send + 'static) -> Self {
        let shared = Arc::new((Mutex::new(Pending::default()), Condvar::new()));
        let worker = shared.clone();
        std::thread::spawn(move || {
            let mut previous = State::default();
            let mut retry_at: Option<Instant> = None;
            loop {
                let (lock, wake) = &*worker;
                let mut pending = lock.lock().unwrap();
                while pending.state == previous && (!pending.stopped || retry_at.is_some()) {
                    if let Some(deadline) = retry_at {
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            break;
                        }
                        pending = wake.wait_timeout(pending, remaining).unwrap().0;
                    } else {
                        pending = wake.wait(pending).unwrap();
                    }
                }
                let state = pending.state;
                let stopped = pending.stopped;
                drop(pending);
                let delivered = send(state);
                retry_at = if delivered {
                    None
                } else {
                    Some(Instant::now() + Duration::from_secs(1))
                };
                previous = state;
                if stopped && delivered {
                    break;
                }
            }
        });
        Self { shared }
    }
    pub fn update(&self, state: State) {
        let (lock, wake) = &*self.shared;
        lock.lock().unwrap().state = state;
        wake.notify_one();
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        let (lock, wake) = &*self.shared;
        let mut pending = lock.lock().unwrap();
        pending.state = State::default();
        pending.stopped = true;
        wake.notify_one();
    }
}

trait NotificationSink {
    fn notify(&mut self, index: usize) -> Option<u32>;
    fn close(&mut self, id: u32) -> bool;
}
#[derive(Default)]
struct Delivery {
    ids: [Option<u32>; 2],
}
impl Delivery {
    fn update(&mut self, state: State, sink: &mut impl NotificationSink) -> bool {
        let mut complete = true;
        for (index, active) in [state.waiting_reminder, state.key_left_reminder]
            .into_iter()
            .enumerate()
        {
            match (active, self.ids[index]) {
                (true, None) => {
                    self.ids[index] = sink.notify(index);
                    complete &= self.ids[index].is_some();
                }
                (false, Some(id)) => {
                    if sink.close(id) {
                        self.ids[index] = None;
                    } else {
                        complete = false;
                    }
                }
                _ => (),
            }
        }
        complete
    }
}
struct Desktop {
    sink: Bus,
    delivery: Delivery,
}
impl Desktop {
    fn new(japanese: bool) -> Self {
        Self {
            sink: Bus {
                connection: None,
                japanese,
            },
            delivery: Delivery::default(),
        }
    }
    fn update(&mut self, state: State) -> bool {
        self.delivery.update(state, &mut self.sink)
    }
}
struct Bus {
    connection: Option<zbus::blocking::Connection>,
    japanese: bool,
}
impl Bus {
    fn proxy(&mut self) -> zbus::Result<zbus::blocking::Proxy<'_>> {
        if self.connection.is_none() {
            let address = keyveil_core::host::local_bus(zbus::Address::session()?)?;
            self.connection = Some(
                zbus::blocking::connection::Builder::address(address)?
                    .method_timeout(Duration::from_secs(2))
                    .build()?,
            );
        }
        zbus::blocking::Proxy::new(
            self.connection.as_ref().unwrap(),
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
        )
    }
}
impl NotificationSink for Bus {
    fn notify(&mut self, index: usize) -> Option<u32> {
        let body = match (index, self.japanese) {
            (0, true) => "YubiKey のタッチを待っています",
            (1, true) => "YubiKey が接続されたままです",
            (0, false) => "Waiting for a YubiKey touch",
            _ => "A YubiKey is still connected",
        };
        let result: zbus::Result<u32> = self.proxy().and_then(|proxy| {
            let hints = std::collections::HashMap::<&str, zbus::zvariant::Value<'_>>::new();
            proxy.call(
                "Notify",
                &(
                    "Keyveil",
                    0u32,
                    "",
                    "Keyveil",
                    body,
                    Vec::<&str>::new(),
                    hints,
                    0i32,
                ),
            )
        });
        if result.is_err() {
            self.connection = None;
        }
        result.ok()
    }
    fn close(&mut self, id: u32) -> bool {
        let result: zbus::Result<()> = self
            .proxy()
            .and_then(|proxy| proxy.call("CloseNotification", &(id,)));
        if result.is_err() {
            self.connection = None;
        }
        result.is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};
    #[test]
    fn failed_notifications_and_cancellations_are_retried() {
        let mut delivery = Delivery::default();
        let mut sink = TestSink {
            fail: true,
            sent: 0,
            closed: Vec::new(),
        };
        let state = State {
            waiting_reminder: true,
            key_left_reminder: false,
        };
        assert!(!delivery.update(state, &mut sink));
        sink.fail = false;
        assert!(delivery.update(state, &mut sink));
        assert_eq!(sink.sent, 2);
        assert!(delivery.update(state, &mut sink));
        assert_eq!(sink.sent, 2);
        sink.fail = true;
        assert!(!delivery.update(State::default(), &mut sink));
        sink.fail = false;
        assert!(delivery.update(State::default(), &mut sink));
        assert_eq!(sink.closed, vec![42, 42]);
        assert!(delivery.update(State::default(), &mut sink));
        assert_eq!(sink.closed.len(), 2);
    }
    struct TestSink {
        fail: bool,
        sent: usize,
        closed: Vec<u32>,
    }
    impl NotificationSink for TestSink {
        fn notify(&mut self, _index: usize) -> Option<u32> {
            self.sent += 1;
            (!self.fail).then_some(42)
        }
        fn close(&mut self, id: u32) -> bool {
            self.closed.push(id);
            !self.fail
        }
    }
    #[test]
    fn failed_delivery_retries_after_delay_without_another_update() {
        let (sent, received) = mpsc::channel();
        let mut calls = 0;
        let output = Output::spawn(move |state| {
            sent.send(state).unwrap();
            calls += 1;
            calls > 1
        });
        let waiting = State {
            waiting_reminder: true,
            key_left_reminder: false,
        };
        output.update(waiting);
        assert_eq!(
            received.recv_timeout(Duration::from_secs(1)).unwrap(),
            waiting
        );
        for _ in 0..10 {
            output.update(waiting);
        }
        assert!(received.recv_timeout(Duration::from_millis(100)).is_err());
        assert_eq!(
            received.recv_timeout(Duration::from_secs(2)).unwrap(),
            waiting
        );
        assert!(received.recv_timeout(Duration::from_millis(100)).is_err());
        drop(output);
        assert_eq!(
            received.recv_timeout(Duration::from_secs(1)).unwrap(),
            State::default()
        );
    }
    #[test]
    fn dropping_output_retries_failed_cleanup() {
        let (sent, received) = mpsc::channel();
        let mut cleanup_attempts = 0;
        let output = Output::spawn(move |state| {
            sent.send(state).unwrap();
            if state == State::default() {
                cleanup_attempts += 1;
                cleanup_attempts > 1
            } else {
                true
            }
        });
        let waiting = State {
            waiting_reminder: true,
            key_left_reminder: false,
        };
        output.update(waiting);
        assert_eq!(
            received.recv_timeout(Duration::from_secs(1)).unwrap(),
            waiting
        );
        drop(output);
        assert_eq!(
            received.recv_timeout(Duration::from_secs(1)).unwrap(),
            State::default()
        );
        assert!(received.recv_timeout(Duration::from_millis(100)).is_err());
        assert_eq!(
            received.recv_timeout(Duration::from_secs(2)).unwrap(),
            State::default()
        );
    }
    #[test]
    fn slow_output_coalesces_changes_without_blocking_producer() {
        let (sent, received) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let output = Output::spawn(move |state| {
            sent.send(state).unwrap();
            blocked.recv().unwrap();
            true
        });
        let waiting = State {
            waiting_reminder: true,
            key_left_reminder: false,
        };
        output.update(waiting);
        assert_eq!(
            received.recv_timeout(Duration::from_secs(1)).unwrap(),
            waiting
        );
        output.update(State {
            waiting_reminder: true,
            key_left_reminder: true,
        });
        output.update(State::default());
        release.send(()).unwrap();
        assert_eq!(
            received.recv_timeout(Duration::from_secs(1)).unwrap(),
            State::default()
        );
        release.send(()).unwrap();
        assert!(received.recv_timeout(Duration::from_millis(30)).is_err());
        drop(output);
        assert_eq!(
            received.recv_timeout(Duration::from_secs(1)).unwrap(),
            State::default()
        );
        release.send(()).unwrap();
    }
}
