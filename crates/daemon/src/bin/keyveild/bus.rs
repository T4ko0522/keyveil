use super::{Arc, Manager, Mutex, lock, now};
use keyveil_daemon::Status;
use std::{sync::mpsc::RecvTimeoutError, thread, time::Duration};
use zbus::{Connection, connection::Builder};

const NAME: &str = "org.keyveil.Status1";
const PATH: &str = "/org/keyveil/Status1";
// Unix socket client IDs start at 1.
const OWNER: u64 = 0;

struct PublicStatus(Status);

#[zbus::interface(name = "org.keyveil.Status1")]
impl PublicStatus {
    #[zbus(property)]
    fn snapshot(&self) -> zbus::fdo::Result<String> {
        serde_json::to_string(&self.0)
            .map_err(|_| zbus::fdo::Error::Failed("status unavailable".into()))
    }
}

fn publish(address: zbus::Address, initial: Status) -> zbus::Result<Connection> {
    zbus::block_on(
        Builder::address(keyveil_core::host::local_bus(address)?)
            .serve_at(PATH, PublicStatus(initial))
            .name(NAME)
            .build(),
    )
}

fn update(server: &Connection, status: Status) -> zbus::Result<()> {
    zbus::block_on(async {
        let interface = server
            .object_server()
            .interface::<_, PublicStatus>(PATH)
            .await?;
        let mut value = interface.get_mut().await;
        value.0 = status;
        value.snapshot_changed(interface.signal_emitter()).await
    })
}

fn run(manager: &Mutex<Manager>) -> zbus::Result<()> {
    let address = zbus::Address::session()?;
    let events = lock(manager)?.subscribe(OWNER, now());
    let Ok(initial) = events.recv() else {
        return Ok(());
    };
    let server = publish(address, initial)?;
    loop {
        drop(lock(manager)?);
        match events.recv_timeout(Duration::from_secs(30)) {
            Ok(status) => update(&server, status)?,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(RecvTimeoutError::Timeout) => {
                // Detect a restarted bus even when there are no requests.
                zbus::block_on(async { zbus::fdo::DBusProxy::new(&server).await?.get_id().await })?;
            }
        }
    }
}

pub(super) fn start(manager: Arc<Mutex<Manager>>) {
    thread::spawn(move || {
        loop {
            let _ = run(&manager);
            let Ok(mut state) = lock(&manager) else {
                break;
            };
            state.disconnect(OWNER);
            drop(state);
            thread::sleep(Duration::from_secs(2));
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    use keyveil_daemon::{Command as Request, Kind, Manager};
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
    };
    use zbus::{Proxy, connection::Builder};

    #[test]
    fn public_bus_snapshot_is_read_only_and_current_after_reconnect() {
        struct Bus(std::process::Child);
        impl Drop for Bus {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut bus = Bus(Command::new("dbus-daemon")
            .args([
                "--config-file=tests/private-session.conf",
                "--nofork",
                "--print-address=1",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap());
        let address = BufReader::new(bus.0.stdout.take().unwrap())
            .lines()
            .next()
            .unwrap()
            .unwrap();
        let mut manager = Manager::default();
        let server = publish(address.parse().unwrap(), manager.status(0)).unwrap();
        let connect = || {
            zbus::block_on(
                Builder::address(address.as_str())
                    .method_timeout(Duration::from_secs(2))
                    .build(),
            )
            .unwrap()
        };
        // The publisher's thread is outside block_on while another runtime reads it.
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let client = connect();
                    let snapshot = zbus::block_on(async {
                        Proxy::new(&client, NAME, PATH, NAME)
                            .await
                            .unwrap()
                            .get_property::<String>("Snapshot")
                            .await
                            .unwrap()
                    });
                    assert_eq!(
                        snapshot,
                        r#"{"state":"idle","kind":null,"queued":0,"elapsed_ms":0}"#
                    );
                })
                .join()
                .unwrap();
        });
        let client = connect();
        let proxy = zbus::block_on(Proxy::new(&client, NAME, PATH, NAME)).unwrap();
        assert_eq!(
            zbus::block_on(proxy.get_property::<String>("Snapshot")).unwrap(),
            r#"{"state":"idle","kind":null,"queued":0,"elapsed_ms":0}"#
        );
        assert!(zbus::block_on(proxy.set_property("Snapshot", "other")).is_err());
        assert!(zbus::block_on(proxy.call::<_, _, ()>("Focus", &())).is_err());
        manager.command(
            1,
            Request::Request {
                id: "private".into(),
                kind: Kind::Interaction,
                deadline_ms: 5000,
            },
            0,
        );
        update(&server, manager.status(1000)).unwrap();
        let expected = r#"{"state":"active","kind":"Interaction","queued":0,"elapsed_ms":1000}"#;
        for _ in 0..100 {
            if zbus::block_on(proxy.get_property::<String>("Snapshot")).unwrap() == expected {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            zbus::block_on(proxy.get_property::<String>("Snapshot")).unwrap(),
            expected
        );
        let next = connect();
        assert_eq!(
            zbus::block_on(async {
                Proxy::new(&next, NAME, PATH, NAME)
                    .await
                    .unwrap()
                    .get_property::<String>("Snapshot")
                    .await
                    .unwrap()
            }),
            expected
        );
    }
}
