use keyveil_daemon::{Status, StatusClient};
use keyveil_overlay::{OverlayState, Scene, Waiting};
use std::{
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
};

pub struct Subscription {
    latest: Arc<Mutex<Option<Option<Status>>>>,
    socket: Arc<Mutex<(bool, Option<UnixStream>)>>,
}
impl Subscription {
    pub fn start(path: PathBuf) -> Self {
        let latest = Arc::new(Mutex::new(None));
        let updates = Arc::downgrade(&latest);
        let socket = Arc::new(Mutex::new((false, None)));
        let shutdown = socket.clone();
        thread::spawn(move || {
            let mut client = StatusClient::connect(&path, true);
            if let Ok(client) = &client {
                let Ok(mut socket) = shutdown.lock() else {
                    return;
                };
                if socket.0 {
                    return;
                }
                socket.1 = client.shutdown_handle().ok();
            }
            loop {
                let value = client.as_mut().ok().and_then(|client| client.read().ok());
                let failed = value.is_none();
                let Some(updates) = updates.upgrade() else {
                    break;
                };
                let Ok(mut latest) = updates.lock() else {
                    break;
                };
                *latest = Some(value);
                if failed {
                    break;
                }
            }
        });
        Self { latest, socket }
    }
    pub fn take(&self) -> Option<Option<Status>> {
        match self.latest.lock() {
            Ok(mut latest) => latest.take(),
            Err(_) => Some(None),
        }
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        // A poisoned subscription is never resumed. Recover only its socket
        // to shut down the blocked reader and discard the subscription.
        let mut connection = match self.socket.lock() {
            Ok(connection) => connection,
            Err(poisoned) => poisoned.into_inner(),
        };
        connection.0 = true;
        if let Some(socket) = connection.1.take() {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
    }
}
pub fn apply(state: &mut OverlayState, status: Option<Status>) {
    state.waiting = status.map(|status| Waiting {
        queued: status.queued,
        elapsed_seconds: if state.scene == Scene::Touch {
            status.elapsed_ms as f64 / 1000.
        } else {
            0.
        },
        // The lease timeout is not the authentication deadline.
        deadline_seconds: None,
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dropping_subscription_closes_an_idle_watch_connection() {
        use std::{
            io::{Read, Write},
            os::unix::net::UnixListener,
            time::Duration,
        };
        let path =
            std::env::temp_dir().join(format!("keyveil-ui-status-{}.sock", std::process::id()));
        let listener = UnixListener::bind(&path).unwrap();
        let (ready, rx) = std::sync::mpsc::channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            keyveil_daemon::read_frame(&mut reader).unwrap();
            serde_json::to_writer(
                &mut stream,
                &Status {
                    state: keyveil_daemon::State::Idle,
                    kind: None,
                    queued: 0,
                    elapsed_ms: 0,
                },
            )
            .unwrap();
            writeln!(stream).unwrap();
            ready.send(()).unwrap();
            assert_eq!(stream.read(&mut [0]).unwrap(), 0);
        });
        let subscription = Subscription::start(path.clone());
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        drop(subscription);
        server.join().unwrap();
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn poisoned_updates_clear_waiting_and_drop_without_panicking() {
        use std::io::Read;
        let (client, mut peer) = UnixStream::pair().unwrap();
        peer.set_read_timeout(Some(std::time::Duration::from_secs(1)))
            .unwrap();
        let subscription = Subscription {
            latest: Arc::new(Mutex::new(None)),
            socket: Arc::new(Mutex::new((false, Some(client)))),
        };
        let latest = subscription.latest.clone();
        let _ = thread::spawn(move || {
            let _guard = latest.lock().unwrap();
            panic!("poison status updates");
        })
        .join();
        assert!(matches!(subscription.take(), Some(None)));
        let socket = subscription.socket.clone();
        let _ = thread::spawn(move || {
            let _guard = socket.lock().unwrap();
            panic!("poison subscription shutdown");
        })
        .join();
        drop(subscription);
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    fn authentication_deadline_is_unknown_and_countdown_is_preserved() {
        let mut state = OverlayState::new(Scene::Countdown);
        state.countdown = 2;
        apply(
            &mut state,
            Some(Status {
                state: keyveil_daemon::State::Active,
                kind: Some(keyveil_daemon::Kind::AgentSudo),
                queued: 3,
                elapsed_ms: 7000,
            }),
        );
        assert_eq!(state.countdown, 2);
        assert_eq!(state.waiting.unwrap().queued, 3);
        assert_eq!(state.waiting.unwrap().remaining_fraction(), None);
        apply(&mut state, None);
        assert!(state.waiting.is_none());
    }
}
