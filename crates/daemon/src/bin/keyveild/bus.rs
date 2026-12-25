use super::{Arc, Manager, Mutex, lock, now};
use keyveil_daemon::Status;
use std::{sync::mpsc::RecvTimeoutError, thread, time::Duration};
use zbus::blocking::{Connection, connection::Builder};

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
    Builder::address(keyveil_core::host::local_bus(address)?)?
        .serve_at(PATH, PublicStatus(initial))?
        .name(NAME)?
        .build()
}

fn update(server: &Connection, status: Status) -> zbus::Result<()> {
    let interface = server.object_server().interface::<_, PublicStatus>(PATH)?;
    let mut value = interface.get_mut();
    value.0 = status;
    async_io::block_on(value.snapshot_changed(interface.signal_emitter()))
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
                zbus::blocking::fdo::DBusProxy::new(&server)?.get_id()?;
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
    use zbus::blocking::{Proxy, connection::Builder};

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
        let connect = || Builder::address(address.as_str()).unwrap().build().unwrap();
        let client = connect();
        let proxy = Proxy::new(&client, NAME, PATH, NAME).unwrap();
        assert_eq!(
            proxy.get_property::<String>("Snapshot").unwrap(),
            r#"{"state":"idle","kind":null,"queued":0,"elapsed_ms":0}"#
        );
        assert!(proxy.set_property("Snapshot", "other").is_err());
        assert!(proxy.call::<_, _, ()>("Focus", &()).is_err());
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
            if proxy.get_property::<String>("Snapshot").unwrap() == expected {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(proxy.get_property::<String>("Snapshot").unwrap(), expected);
        let next = connect();
        assert_eq!(
            Proxy::new(&next, NAME, PATH, NAME)
                .unwrap()
                .get_property::<String>("Snapshot")
                .unwrap(),
            expected
        );
    }
}
