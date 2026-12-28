//! A guard for a compositor selected by a system administrator.
use super::{BUDGET, MANAGER, ROOT, SERVICE, SESSION};
use futures_lite::{StreamExt, future::poll_once};
use keyveil_core::host::bus_with_timeout;
use std::{
    io,
    os::{fd::OwnedFd, unix::net::UnixStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use zbus::{Connection, MatchRule, Message, MessageStream, OwnedObjectPath, Proxy};

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_ROOT: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";
const SYSTEMD_SERVICE: &str = "org.freedesktop.systemd1.Service";
const SYSTEMD_UNIT: &str = "org.freedesktop.systemd1.Unit";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// Ties one request to a live, unlocked local Wayland session and a compositor
/// whose MainPID belongs to the system service selected by the administrator.
/// A false result is permanent. Create a new guard for a new request.
pub struct DisplaySession {
    live: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    display: UnixStream,
    compositor: OwnedFd,
    worker: Option<JoinHandle<()>>,
}

impl DisplaySession {
    pub fn verify(display: &UnixStream, uid: u32, unit: &str) -> io::Result<Self> {
        Self::verify_at(display, uid, unit, "unix:path=/run/dbus/system_bus_socket")
    }

    fn verify_at(display: &UnixStream, uid: u32, unit: &str, address: &str) -> io::Result<Self> {
        if !unit.ends_with(".service")
            || unit.len() > 255
            || !unit
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.@:-\\".contains(&b))
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let peer = rustix::net::sockopt::socket_peercred(display)?;
        if peer.uid.as_raw() != uid {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let pid = peer.pid.as_raw_nonzero().get() as u32;
        let compositor =
            rustix::process::pidfd_open(peer.pid, rustix::process::PidfdFlags::empty())?;
        let display = display.try_clone()?;
        let monitor = bus_with_timeout(Monitor::connect(address, uid, pid, unit), BUDGET)
            .map_err(|error| io::Error::new(io::ErrorKind::PermissionDenied, error))?;
        let live = Arc::new(AtomicBool::new(true));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_live = live.clone();
        let thread_stop = stop.clone();
        let worker = thread::Builder::new()
            .name("display-session".into())
            .spawn(move || {
                let mut monitor = monitor;
                while !thread_stop.load(Ordering::Acquire) {
                    if !bus_with_timeout(monitor.check(), BUDGET).unwrap_or(false) {
                        break;
                    }
                    match bus_with_timeout(
                        async { Ok(monitor.signals.next().await) },
                        Duration::from_millis(250),
                    ) {
                        Ok(Some(Ok(message))) if !monitor.invalidates(&message) => (),
                        Err(zbus::Error::InputOutput(error))
                            if error.kind() == io::ErrorKind::TimedOut => {}
                        _ => break,
                    }
                }
                thread_live.store(false, Ordering::Release);
            })?;
        let guard = Self {
            live,
            stop,
            display,
            compositor,
            worker: Some(worker),
        };
        if !guard.active() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(guard)
    }

    pub fn active(&self) -> bool {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let mut descriptors = [
            PollFd::new(&self.display, PollFlags::RDHUP),
            PollFd::new(&self.compositor, PollFlags::IN),
        ];
        let connected = poll(
            &mut descriptors,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            }),
        )
        .is_ok_and(|count| count == 0);
        if !connected
            || self
                .worker
                .as_ref()
                .is_none_or(|worker| worker.is_finished())
        {
            self.live.store(false, Ordering::Release);
        }
        self.live.load(Ordering::Acquire)
    }
}

impl Drop for DisplaySession {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Monitor {
    bus: Connection,
    signals: futures_lite::stream::Boxed<zbus::Result<Message>>,
    login_owner: String,
    systemd_owner: String,
    session: OwnedObjectPath,
    unit: OwnedObjectPath,
    uid: u32,
    pid: u32,
}

async fn proxy<'a>(
    bus: &'a Connection,
    name: &'a str,
    path: &'a str,
    interface: &'a str,
) -> zbus::Result<Proxy<'a>> {
    zbus::proxy::Builder::new(bus)
        .destination(name)
        .path(path)
        .interface(interface)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
}

impl Monitor {
    async fn connect(address: &str, uid: u32, pid: u32, unit_name: &str) -> zbus::Result<Self> {
        let bus = zbus::connection::Builder::address(address.parse::<zbus::Address>()?)
            .method_timeout(BUDGET)
            .build()
            .await?;
        // Filter before queueing. An unfiltered unit reload can fill the
        // signal queue and block the property replies needed to drain it.
        let capacity = std::num::NonZeroUsize::new(64);
        let signal = || MatchRule::builder().msg_type(zbus::message::Type::Signal);
        let ownership = |name: &'static str| {
            signal()
                .sender("org.freedesktop.DBus")
                .interface("org.freedesktop.DBus")
                .member("NameOwnerChanged")
                .arg(0, name)
                .build()
        };
        let owners = MessageStream::for_match_rule(ownership(SERVICE)?, &bus, capacity)
            .await?
            .or(MessageStream::for_match_rule(ownership(SYSTEMD)?, &bus, capacity).await?);
        let dbus = zbus::fdo::DBusProxy::new(&bus).await?;
        let login_owner = dbus.get_name_owner(SERVICE.try_into()?).await?.to_string();
        let systemd_owner = dbus.get_name_owner(SYSTEMD.try_into()?).await?.to_string();
        // Subscribe before looking up the session. Even a short lock during
        // the first snapshot must be retained after the desktop unlocks.
        let login_rule = signal()
            .sender(login_owner.as_str())
            .path_namespace(ROOT)
            .build()?;
        let sessions = MessageStream::for_match_rule(login_rule, &bus, capacity).await?;
        let manager = proxy(&bus, &systemd_owner, SYSTEMD_ROOT, SYSTEMD_MANAGER).await?;
        manager.call::<_, _, ()>("Subscribe", &()).await?;
        let unit: OwnedObjectPath = manager.call("GetUnit", &(unit_name,)).await?;
        let unit_rule = signal()
            .sender(systemd_owner.as_str())
            .path(unit.as_str())
            .interface(PROPERTIES)
            .member("PropertiesChanged")
            .build()?;
        let compositor = MessageStream::for_match_rule(unit_rule, &bus, capacity).await?;
        let signals = Box::pin(owners.or(sessions).or(compositor));
        let login = proxy(&bus, &login_owner, ROOT, MANAGER).await?;
        let session = login.call("GetSessionByPID", &(pid,)).await?;
        let mut monitor = Self {
            bus,
            signals,
            login_owner,
            systemd_owner,
            session,
            unit,
            uid,
            pid,
        };
        if !monitor.check().await? {
            return Err(zbus::Error::InvalidReply);
        }
        Ok(monitor)
    }

    async fn snapshot(&self) -> zbus::Result<bool> {
        let service = proxy(
            &self.bus,
            &self.systemd_owner,
            self.unit.as_str(),
            SYSTEMD_SERVICE,
        )
        .await?;
        let main: u32 = service.get_property("MainPID").await?;
        let unit = proxy(
            &self.bus,
            &self.systemd_owner,
            self.unit.as_str(),
            SYSTEMD_UNIT,
        )
        .await?;
        let state: String = unit.get_property("ActiveState").await?;
        let login = proxy(&self.bus, &self.login_owner, ROOT, MANAGER).await?;
        let sleeping: bool = login.get_property("PreparingForSleep").await?;
        let path: OwnedObjectPath = login.call("GetSessionByPID", &(self.pid,)).await?;
        let session = proxy(&self.bus, &self.login_owner, self.session.as_str(), SESSION).await?;
        let user: (u32, OwnedObjectPath) = session.get_property("User").await?;
        let kind: String = session.get_property("Type").await?;
        let remote: bool = session.get_property("Remote").await?;
        let active: bool = session.get_property("Active").await?;
        let locked: bool = session.get_property("LockedHint").await?;
        Ok(main == self.pid
            && state == "active"
            && !sleeping
            && path == self.session
            && user.0 == self.uid
            && kind == "wayland"
            && !remote
            && active
            && !locked)
    }

    async fn check(&mut self) -> zbus::Result<bool> {
        if !self.snapshot().await? {
            return Ok(false);
        }
        while let Some(message) = poll_once(self.signals.next()).await {
            let Some(message) = message else {
                return Ok(false);
            };
            if self.invalidates(&message?) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn invalidates(&self, message: &Message) -> bool {
        let header = message.header();
        let sender = header.sender().map(|s| s.as_str());
        let interface = header.interface().map(|s| s.as_str());
        let member = header.member().map(|s| s.as_str());
        let path = header.path().map(|s| s.as_str());
        if sender == Some("org.freedesktop.DBus") && member == Some("NameOwnerChanged") {
            return message
                .body()
                .deserialize::<(&str, &str, &str)>()
                .map_or(true, |(name, _, _)| [SERVICE, SYSTEMD].contains(&name));
        }
        if sender == Some(self.login_owner.as_str()) {
            if path == Some(ROOT) && interface == Some(MANAGER) && member == Some("PrepareForSleep")
            {
                return message.body().deserialize::<bool>().unwrap_or(true);
            }
            if path == Some(self.session.as_str()) {
                if interface == Some(SESSION) && member == Some("Lock") {
                    return true;
                }
                if interface == Some(PROPERTIES) && member == Some("PropertiesChanged") {
                    return changed(
                        message,
                        SESSION,
                        &["Active", "LockedHint", "Type", "Remote", "User"],
                        |_| false,
                    );
                }
            }
            if path == Some(ROOT) && interface == Some(MANAGER) && member == Some("SessionRemoved")
            {
                return message
                    .body()
                    .deserialize::<(&str, OwnedObjectPath)>()
                    .map_or(true, |(_, path)| path == self.session);
            }
        }
        sender == Some(self.systemd_owner.as_str())
            && path == Some(self.unit.as_str())
            && interface == Some(PROPERTIES)
            && member == Some("PropertiesChanged")
            // daemon-reload republishes the same values for unchanged units.
            // The original pidfd and Wayland connection must also remain live.
            && (changed(message, SYSTEMD_SERVICE, &["MainPID"], |value| {
                u32::try_from(value).ok() == Some(self.pid)
            }) || changed(message, SYSTEMD_UNIT, &["ActiveState"], |value| {
                <&str>::try_from(value).ok() == Some("active")
            }))
    }
}

fn changed(
    message: &Message,
    interface: &str,
    names: &[&str],
    unchanged: impl Fn(&zbus::OwnedVariant) -> bool,
) -> bool {
    type Change<'a> = (
        &'a str,
        std::collections::HashMap<&'a str, zbus::OwnedVariant>,
        Vec<&'a str>,
    );
    message
        .body()
        .deserialize::<Change<'_>>()
        .map_or(true, |(kind, values, invalidated)| {
            kind == interface
                && names.iter().any(|key| {
                    invalidated.contains(key) || values.get(key).is_some_and(|v| !unchanged(v))
                })
        })
}

#[cfg(test)]
mod tests;
