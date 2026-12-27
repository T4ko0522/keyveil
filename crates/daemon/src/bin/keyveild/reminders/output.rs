use super::State;
use keyveil_core::Notifications;
use std::{
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Pending {
    state: State,
    config: Notifications,
    stopped: bool,
}
pub struct Output {
    shared: Arc<(Mutex<Pending>, Condvar)>,
}
impl Default for Output {
    fn default() -> Self {
        let mut desktop = Desktop::new(keyveil_core::japanese());
        Self::spawn_configured(move |state, config| desktop.update(state, config))
    }
}
impl Output {
    #[cfg(test)]
    fn spawn(mut send: impl FnMut(State) -> bool + Send + 'static) -> Self {
        Self::spawn_configured(move |state, _| send(state))
    }
    fn spawn_configured(
        mut send: impl FnMut(State, Notifications) -> bool + Send + 'static,
    ) -> Self {
        let shared = Arc::new((Mutex::new(Pending::default()), Condvar::new()));
        let worker = shared.clone();
        std::thread::spawn(move || {
            let mut previous = State::default();
            let mut previous_config = Notifications::default();
            let mut retry_at: Option<Instant> = None;
            'worker: loop {
                let (lock, wake) = &*worker;
                let Ok(mut pending) = lock.lock() else {
                    break;
                };
                while pending.state == previous
                    && pending.config == previous_config
                    && (!pending.stopped || retry_at.is_some())
                {
                    if let Some(deadline) = retry_at {
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            break;
                        }
                        pending = match wake.wait_timeout(pending, remaining) {
                            Ok((pending, _)) => pending,
                            Err(_) => break 'worker,
                        };
                    } else {
                        pending = match wake.wait(pending) {
                            Ok(pending) => pending,
                            Err(_) => break 'worker,
                        };
                    }
                }
                let state = pending.state;
                let config = pending.config;
                let stopped = pending.stopped;
                drop(pending);
                let delivered = send(state, config);
                retry_at = if delivered {
                    None
                } else {
                    Some(Instant::now() + Duration::from_secs(1))
                };
                previous = state;
                previous_config = config;
                if stopped && delivered {
                    return;
                }
            }
            // A failed producer must not leave a stale reminder on the desktop.
            while !send(State::default(), previous_config) {
                std::thread::sleep(Duration::from_secs(1));
            }
        });
        Self { shared }
    }
    #[cfg(test)]
    pub fn update(&self, state: State) {
        self.update_configured(state, Notifications::default());
    }
    pub fn update_configured(&self, state: State, config: Notifications) {
        let (lock, wake) = &*self.shared;
        if let Ok(mut pending) = lock.lock() {
            pending.state = state;
            pending.config = config;
        }
        wake.notify_one();
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        let (lock, wake) = &*self.shared;
        if let Ok(mut pending) = lock.lock() {
            pending.state = State::default();
            pending.stopped = true;
        }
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
    cues: Cues,
}
impl Desktop {
    fn new(japanese: bool) -> Self {
        Self {
            sink: Bus {
                connection: None,
                japanese,
            },
            delivery: Delivery::default(),
            cues: Cues::default(),
        }
    }
    fn update(&mut self, state: State, config: Notifications) -> bool {
        self.cues.update(state, config, run);
        self.delivery.update(
            if config.desktop {
                state
            } else {
                State::default()
            },
            &mut self.sink,
        )
    }
}
struct Bus {
    connection: Option<zbus::Connection>,
    japanese: bool,
}
impl Bus {
    async fn proxy(&mut self) -> zbus::Result<zbus::Proxy<'_>> {
        let connection = match &mut self.connection {
            Some(connection) => connection,
            slot => {
                let address = keyveil_core::host::local_bus(zbus::Address::session()?)?;
                slot.insert(
                    zbus::connection::Builder::address(address)
                        .method_timeout(Duration::from_secs(2))
                        .build()
                        .await?,
                )
            }
        };
        zbus::Proxy::new(
            connection,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
        )
        .await
    }
}
impl NotificationSink for Bus {
    fn notify(&mut self, index: usize) -> Option<u32> {
        let body = message(index, self.japanese);
        let result: zbus::Result<u32> = zbus::block_on(async {
            let proxy = self.proxy().await?;
            let mut hints =
                std::collections::HashMap::from([("suppress-sound", zbus::Variant::Bool(true))]);
            if let Some(uri) = option_env!("KEYVEIL_NOTIFICATION_ICON_URI") {
                hints.insert("image-path", zbus::Variant::from(uri));
            }
            proxy
                .call(
                    "Notify",
                    &(
                        "Keyveil",
                        0u32,
                        "keyveil",
                        "Keyveil",
                        body,
                        Vec::<&str>::new(),
                        hints,
                        0i32,
                    ),
                )
                .await
        });
        if result.is_err() {
            self.connection = None;
        }
        result.ok()
    }
    fn close(&mut self, id: u32) -> bool {
        let result: zbus::Result<()> =
            zbus::block_on(async { self.proxy().await?.call("CloseNotification", &(id,)).await });
        if result.is_err() {
            self.connection = None;
        }
        result.is_ok()
    }
}

fn message(index: usize, japanese: bool) -> &'static str {
    match (index, japanese) {
        (0, true) => "セキュリティキーのタッチを待っています",
        (1, true) => "YubiKey が接続されたままです",
        (0, false) => "Waiting for a security key touch",
        _ => "A YubiKey is still connected",
    }
}
#[derive(Default)]
struct Cues {
    active: [[bool; 2]; 2],
}
impl Cues {
    fn update(&mut self, state: State, config: Notifications, mut emit: impl FnMut(&str, &[&str])) {
        for (index, active) in [state.waiting_reminder, state.key_left_reminder]
            .into_iter()
            .enumerate()
        {
            for (channel, enabled) in [config.sound, config.speech].into_iter().enumerate() {
                let active = active && enabled;
                if active && !self.active[index][channel] {
                    if channel == 0 {
                        emit("canberra-gtk-play", &["--id", "message-new-instant"]);
                    } else {
                        emit(
                            "spd-say",
                            &[
                                "--application-name",
                                "Keyveil",
                                "--",
                                message(index, keyveil_core::japanese()),
                            ],
                        );
                    }
                }
                self.active[index][channel] = active;
            }
        }
    }
}
fn run(program: &str, args: &[&str]) {
    use std::process::{Command, Stdio};
    let Ok(mut child) = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn touch_wait_does_not_assume_a_device_brand() {
        assert_eq!(
            super::message(0, true),
            "セキュリティキーのタッチを待っています"
        );
        assert_eq!(super::message(0, false), "Waiting for a security key touch");
    }
    use super::*;
    use std::{sync::mpsc, time::Duration};
    #[test]
    fn audio_outputs_are_independent_and_only_emit_fixed_messages_on_activation() {
        let mut cues = Cues::default();
        let mut sent = Vec::new();
        let mut emit = |program: &str, args: &[&str]| {
            sent.push((
                program.to_owned(),
                args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            ))
        };
        let state = State {
            waiting_reminder: true,
            key_left_reminder: false,
        };
        cues.update(state, Notifications::default(), &mut emit);
        let mut config = Notifications {
            desktop: false,
            sound: true,
            speech: false,
            ..Notifications::default()
        };
        cues.update(state, config, &mut emit);
        cues.update(state, config, &mut emit);
        config.speech = true;
        cues.update(state, config, &mut emit);
        cues.update(State::default(), config, &mut emit);
        drop(emit);
        assert_eq!(sent.len(), 2);
        assert_eq!(
            sent[0],
            (
                "canberra-gtk-play".into(),
                vec!["--id".into(), "message-new-instant".into()]
            )
        );
        assert_eq!(sent[1].0, "spd-say");
        assert_eq!(
            sent[1].1.last().unwrap(),
            message(0, keyveil_core::japanese())
        );
        cues.update(state, Notifications::default(), |_, _| {
            panic!("disabled output")
        });
    }
    #[test]
    fn reload_reaches_output_without_a_state_change() {
        let (sent, received) = mpsc::channel();
        let output = Output::spawn_configured(move |state, config| {
            sent.send((state, config)).unwrap();
            true
        });
        let config = Notifications {
            desktop: false,
            ..Notifications::default()
        };
        output.update_configured(State::default(), config);
        assert_eq!(
            received.recv_timeout(Duration::from_secs(1)).unwrap(),
            (State::default(), config)
        );
    }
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
    fn poisoned_output_clears_notifications_and_stops_without_panicking() {
        let (sent, received) = mpsc::channel();
        let output = Output::spawn(move |state| sent.send(state).is_ok());
        let waiting = State {
            waiting_reminder: true,
            key_left_reminder: false,
        };
        output.update(waiting);
        assert_eq!(
            received.recv_timeout(Duration::from_secs(1)).unwrap(),
            waiting
        );
        let shared = output.shared.clone();
        assert!(
            std::thread::spawn(move || {
                let _guard = shared.0.lock().unwrap();
                panic!("poison notification state");
            })
            .join()
            .is_err()
        );
        output.update(waiting);
        drop(output);
        assert_eq!(
            received.recv_timeout(Duration::from_secs(2)).unwrap(),
            State::default()
        );
        assert!(received.recv_timeout(Duration::from_secs(2)).is_err());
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
