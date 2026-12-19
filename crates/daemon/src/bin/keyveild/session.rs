use super::*;
use std::sync::mpsc;
enum Change {
    Ready(bool),
    Invalidate,
    Sleep(bool),
}

fn supervise(
    manager: &Mutex<Manager>,
    events: mpsc::Receiver<Change>,
    snapshot: impl Fn() -> bool,
) {
    let mut sleeping = true;
    loop {
        match events.recv_timeout(Duration::from_secs(1)) {
            Ok(Change::Ready(value) | Change::Sleep(value)) => sleeping = value,
            Ok(Change::Invalidate) => manager.lock().unwrap().set_locked(true),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => (),
        }
        let locked = sleeping || !snapshot();
        let mut m = manager.lock().unwrap();
        m.set_locked(locked);
        m.expire(now());
    }
    manager.lock().unwrap().set_locked(true);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_lock_revokes_even_when_every_snapshot_is_unlocked() {
        let mut m = Manager::default();
        let request = Command::Request {
            id: "test".into(),
            kind: keyveil_daemon::Kind::Interaction,
            deadline_ms: u64::MAX,
        };
        assert!(matches!(m.command(1, request, 0), Event::Granted { .. }));
        let manager = Mutex::new(m);
        let (tx, rx) = mpsc::channel();
        tx.send(Change::Ready(false)).unwrap();
        tx.send(Change::Invalidate).unwrap();
        tx.send(Change::Sleep(false)).unwrap();
        drop(tx);
        let samples = std::cell::Cell::new(0);
        supervise(&manager, rx, || {
            samples.set(samples.get() + 1);
            if samples.get() == 3 {
                assert!(matches!(
                    manager.lock().unwrap().command(1, Command::Poll, 1),
                    Event::Revoked { .. }
                ));
            }
            true
        });
        assert_eq!(samples.get(), 3);
    }
}

pub(super) fn start(manager: Arc<Mutex<Manager>>) {
    manager.lock().unwrap().set_locked(true);
    std::thread::spawn(move || {
        loop {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = monitor(tx);
            });
            supervise(&manager, rx, session_unlocked);
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

fn monitor(tx: mpsc::Sender<Change>) -> Result<(), Box<dyn std::error::Error>> {
    use zbus::{
        MatchRule,
        blocking::{Connection, MessageIterator, Proxy},
        message::Type,
        zvariant::{OwnedObjectPath, OwnedValue},
    };
    const SERVICE: &str = "org.freedesktop.login1";
    const ROOT: &str = "/org/freedesktop/login1";
    const MANAGER: &str = "org.freedesktop.login1.Manager";
    const SESSION: &str = "org.freedesktop.login1.Session";
    let session = std::env::var("XDG_SESSION_ID")?;
    let bus = Connection::system()?;
    let proxy = Proxy::new(&bus, SERVICE, ROOT, MANAGER)?;
    let path: OwnedObjectPath = proxy.call("GetSession", &(session,))?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(SERVICE)?
        .path_namespace(ROOT)?
        .build();
    let signals = MessageIterator::for_match_rule(rule, &bus, Some(64))?;
    tx.send(Change::Ready(proxy.get_property("PreparingForSleep")?))?;
    for signal in signals {
        let message = signal?;
        let header = message.header();
        let Some(object) = header.path() else {
            continue;
        };
        let interface = header.interface().map(|s| s.as_str());
        let member = header.member().map(|s| s.as_str());
        if object.as_str() == ROOT
            && interface == Some(MANAGER)
            && member == Some("PrepareForSleep")
        {
            tx.send(Change::Sleep(message.body().deserialize()?))?;
        } else if object.as_str() == path.as_str() {
            match (interface, member) {
                (Some(SESSION), Some("Lock")) => tx.send(Change::Invalidate)?,
                (Some("org.freedesktop.DBus.Properties"), Some("PropertiesChanged")) => {
                    let body = message.body();
                    let (name, changed, invalidated): (
                        &str,
                        std::collections::HashMap<&str, OwnedValue>,
                        Vec<&str>,
                    ) = body.deserialize()?;
                    if name == SESSION
                        && ["Active", "LockedHint"]
                            .iter()
                            .any(|key| changed.contains_key(key) || invalidated.contains(key))
                    {
                        // Even if loginctl already sees the subsequent unlock, revoke first.
                        tx.send(Change::Invalidate)?;
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}
