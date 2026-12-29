//! A guard for a compositor selected by a system administrator.
mod signals;
mod target;
mod user;
use super::{BUDGET, MANAGER, ROOT, SERVICE, SESSION};
use futures_lite::{
    StreamExt,
    future::{or, poll_once},
};
use keyveil_core::host::bus_with_timeout;
use signals::{Change, Subscriptions, changed};
use std::{
    io::{self, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
pub use target::DisplayTarget;
use zbus::{Connection, Message, OwnedObjectPath, Proxy};

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_ROOT: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";
const SYSTEMD_SERVICE: &str = "org.freedesktop.systemd1.Service";
const SYSTEMD_UNIT: &str = "org.freedesktop.systemd1.Unit";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const SYSTEM_BUS: &str = "unix:path=/run/dbus/system_bus_socket";
const POLL_INTERVAL: Duration = Duration::from_millis(250);

enum Binding {
    System(OwnedObjectPath, u32),
    User(user::Peer),
}

// Only the initial diagnostic exposes the reason. A non-ready result is
// terminal for a live request, including a failed or unavailable query.
#[derive(PartialEq, Eq)]
enum DisplayCheck {
    Ready,
    SessionUnavailable,
    UnitUnavailable,
    PlacementMismatch,
    AmbiguousSession,
}

impl DisplayCheck {
    fn require_ready(self) -> Result<(), &'static str> {
        match self {
            Self::Ready => Ok(()),
            Self::SessionUnavailable => Err("session-unavailable"),
            Self::UnitUnavailable => Err("unit-unavailable"),
            Self::PlacementMismatch => Err("placement-mismatch"),
            Self::AmbiguousSession => Err("ambiguous-session"),
        }
    }
}

/// Ties one request to a live, unlocked local Wayland session and a compositor
/// bound to a system service or the configured user placement.
/// A false result is permanent. Create a new guard for a new request.
pub struct DisplaySession {
    live: Arc<AtomicBool>,
    checks: zruntime::mpmc::Sender<mpsc::SyncSender<()>>,
    display: UnixStream,
    compositor: OwnedFd,
    worker: Option<JoinHandle<()>>,
}

impl DisplaySession {
    fn from_connector(
        endpoint: UnixStream,
        uid: u32,
        placement: user::Placement,
    ) -> io::Result<(UnixStream, Self)> {
        // PID 1 owns the private activation socket. Send the discovery
        // request only after the foreground snapshot and subscriptions exist.
        let server = rustix::net::sockopt::socket_peercred(&endpoint)?;
        if !server.uid.is_root() || server.pid.as_raw_nonzero().get() != 1 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        endpoint.set_read_timeout(Some(Duration::from_secs(3)))?;
        Self::discover_at(uid, SYSTEM_BUS, placement, || {
            (&endpoint)
                .write_all(b"?")
                .map_err(|_| "connector-unavailable")?;
            crate::streams::receive_one(&endpoint)
                .map(UnixStream::from)
                .map_err(|_| "socket-unavailable")
        })
        .map_err(|reason| io::Error::new(io::ErrorKind::PermissionDenied, reason))
    }

    fn discover_at(
        uid: u32,
        address: &str,
        placement: user::Placement,
        select: impl FnOnce() -> Result<UnixStream, &'static str>,
    ) -> Result<(UnixStream, Self), &'static str> {
        let (sources, session, foreground) = bus_with_timeout(
            async {
                let (sources, lookup) = Subscriptions::begin(address).await?;
                let (session, foreground) = user::Foreground::identify(&sources, uid).await?;
                let sources = sources
                    .for_login(lookup, &session, Some(&foreground))
                    .await?;
                Ok((sources, session, foreground))
            },
            BUDGET,
        )
        .map_err(|_| "session-unavailable")?;
        let display = select()?;
        let peer =
            rustix::net::sockopt::socket_peercred(&display).map_err(|_| "peer-credentials")?;
        if peer.uid.as_raw() != uid {
            return Err("peer-mismatch");
        }
        let compositor =
            nix::sys::socket::getsockopt(&display, nix::sys::socket::sockopt::PeerPidfd)
                .map_err(|_| "peer-pidfd")?;
        display
            .set_nonblocking(false)
            .map_err(|_| "connect-failed")?;
        let mut monitor = Monitor {
            sources,
            uid,
            session,
            binding: Binding::User(user::Peer {
                foreground,
                placement,
                process: compositor.try_clone().map_err(|_| "peer-pidfd")?,
            }),
        };
        bus_with_timeout(monitor.check(), BUDGET)
            .unwrap_or(DisplayCheck::SessionUnavailable)
            .require_ready()?;
        let guard =
            Self::guard(&display, compositor, monitor).map_err(|_| "session-unavailable")?;
        Ok((display, guard))
    }

    /// Exercise the configured placement and login checks as the desktop user.
    pub fn diagnose_user(
        placement: &str,
        select: impl FnOnce() -> Result<UnixStream, &'static str>,
    ) -> Result<(), &'static str> {
        Self::discover_at(
            rustix::process::geteuid().as_raw(),
            SYSTEM_BUS,
            user::Placement::parse(placement)?,
            select,
        )
        .map(|_| ())
    }

    /// A raw Wayland socket can be verified only against a system service.
    pub fn verify(display: &UnixStream, uid: u32, unit: &str) -> io::Result<Self> {
        Self::verify_at(display, uid, unit, SYSTEM_BUS)
    }

    fn verify_at(display: &UnixStream, uid: u32, unit: &str, address: &str) -> io::Result<Self> {
        check_unit(unit)?;
        let peer = rustix::net::sockopt::socket_peercred(display)?;
        if peer.uid.as_raw() != uid {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let pid = peer.pid.as_raw_nonzero().get() as u32;
        let compositor =
            rustix::process::pidfd_open(peer.pid, rustix::process::PidfdFlags::empty())?;
        let monitor = bus_with_timeout(Monitor::system(address, uid, unit, pid), BUDGET)
            .map_err(|error| io::Error::new(io::ErrorKind::PermissionDenied, error))?;
        Self::guard(display, compositor, monitor)
    }

    fn guard(display: &UnixStream, compositor: OwnedFd, monitor: Monitor) -> io::Result<Self> {
        let display = display.try_clone()?;
        let live = Arc::new(AtomicBool::new(true));
        let (checks, requests) = zruntime::mpmc::bounded(std::num::NonZeroUsize::MIN);
        let thread_live = live.clone();
        let worker = thread::Builder::new()
            .name("display-session".into())
            .spawn(move || {
                monitor.watch(requests);
                thread_live.store(false, Ordering::Release);
            })?;
        let guard = Self {
            live,
            checks,
            display,
            compositor,
            worker: Some(worker),
        };
        if !guard.active() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(guard)
    }

    /// A permission or an answer must not rely on the last periodic snapshot.
    /// Use the original subscriptions so a short lock cannot be missed.
    pub fn revalidate(&self) -> bool {
        let (tx, rx) = mpsc::sync_channel(1);
        if !self.active() || self.checks.try_send(tx).is_err() || rx.recv_timeout(BUDGET).is_err() {
            self.live.store(false, Ordering::Release);
        }
        self.active()
    }

    /// A dialog needs its own Wayland connection. Its peer must be the same
    /// live process selected when this operation began. Both guards check
    /// their original pidfds after reading the numeric peer credentials.
    pub fn permits_dialog(&self, dialog: &Self) -> bool {
        use rustix::net::sockopt::socket_peercred;
        let (Ok(expected), Ok(actual)) = (
            socket_peercred(&self.display),
            socket_peercred(&dialog.display),
        ) else {
            return false;
        };
        expected.uid == actual.uid
            && expected.pid == actual.pid
            && self.revalidate()
            && dialog.revalidate()
            && self.active()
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

fn check_unit(unit: &str) -> io::Result<()> {
    if unit.len() <= ".service".len()
        || !unit.ends_with(".service")
        || unit.len() > 255
        || !unit
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.@:-\\".contains(&b))
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

impl Drop for DisplaySession {
    fn drop(&mut self) {
        self.checks.close();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Monitor {
    sources: Subscriptions,
    session: OwnedObjectPath,
    binding: Binding,
    uid: u32,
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
    fn watch(mut self, requests: zruntime::mpmc::Receiver<mpsc::SyncSender<()>>) {
        enum Wake {
            Signal(Option<zbus::Result<Message>>),
            Check(Option<mpsc::SyncSender<()>>),
        }
        let mut deadline = Instant::now() + POLL_INTERVAL;
        loop {
            // A queued handoff takes priority. Its snapshot also consumes
            // pending revocations before an answer can leave the broker.
            let next = or(
                async { Ok(Wake::Check(requests.recv().await.ok())) },
                async { Ok(Wake::Signal(self.sources.signals.next().await)) },
            );
            let reply =
                match bus_with_timeout(next, deadline.saturating_duration_since(Instant::now())) {
                    Ok(Wake::Check(Some(sender))) => Some(sender),
                    Ok(Wake::Signal(Some(Ok(message)))) => match self.change(&message) {
                        Change::Revoke => return,
                        Change::Ignore if Instant::now() < deadline => continue,
                        Change::Recheck | Change::Ignore => None,
                    },
                    Err(zbus::Error::InputOutput(error))
                        if error.kind() == io::ErrorKind::TimedOut =>
                    {
                        None
                    }
                    _ => return,
                };
            if !matches!(
                bus_with_timeout(self.check(), BUDGET),
                Ok(DisplayCheck::Ready)
            ) {
                return;
            }
            deadline = Instant::now() + POLL_INTERVAL;
            if let Some(sender) = reply
                && sender.send(()).is_err()
            {
                return;
            }
        }
    }

    async fn system(address: &str, uid: u32, unit_name: &str, pid: u32) -> zbus::Result<Self> {
        let (sources, lookup) = Subscriptions::begin(address).await?;
        let bus = &sources.bus;
        let manager = proxy(bus, &sources.systemd_owner, SYSTEMD_ROOT, SYSTEMD_MANAGER).await?;
        manager.call::<_, _, ()>("Subscribe", &()).await?;
        let unit: OwnedObjectPath = manager.call("GetUnit", &(unit_name,)).await?;
        let sources = sources.with_unit(&unit).await?;
        let login = proxy(&sources.bus, &sources.login_owner, ROOT, MANAGER).await?;
        let session = login.call("GetSessionByPID", &(pid,)).await?;
        let sources = sources.for_login(lookup, &session, None).await?;
        let mut monitor = Self {
            sources,
            session,
            binding: Binding::System(unit, pid),
            uid,
        };
        if monitor.check().await? != DisplayCheck::Ready {
            return Err(zbus::Error::InvalidReply);
        }
        Ok(monitor)
    }

    async fn snapshot(&self) -> zbus::Result<DisplayCheck> {
        let login = proxy(&self.sources.bus, &self.sources.login_owner, ROOT, MANAGER).await?;
        let sleeping: bool = login.get_property("PreparingForSleep").await?;
        let session = proxy(
            &self.sources.bus,
            &self.sources.login_owner,
            self.session.as_str(),
            SESSION,
        )
        .await?;
        let user: (u32, OwnedObjectPath) = session.get_property("User").await?;
        if sleeping
            || user.0 != self.uid
            || session.get_property::<String>("Type").await? != "wayland"
            || session.get_property::<bool>("Remote").await?
            || !session.get_property::<bool>("Active").await?
            || session.get_property::<bool>("LockedHint").await?
        {
            return Ok(DisplayCheck::SessionUnavailable);
        }
        match &self.binding {
            Binding::System(unit, pid) => {
                let service = proxy(
                    &self.sources.bus,
                    &self.sources.systemd_owner,
                    unit.as_str(),
                    SYSTEMD_SERVICE,
                )
                .await?;
                let main: u32 = service.get_property("MainPID").await?;
                let unit = proxy(
                    &self.sources.bus,
                    &self.sources.systemd_owner,
                    unit.as_str(),
                    SYSTEMD_UNIT,
                )
                .await?;
                let state: String = unit.get_property("ActiveState").await?;
                let path: OwnedObjectPath = login.call("GetSessionByPID", &(*pid,)).await?;
                if main == *pid && state == "active" && path == self.session {
                    Ok(DisplayCheck::Ready)
                } else {
                    Ok(DisplayCheck::SessionUnavailable)
                }
            }
            Binding::User(peer) => peer.check(self, &session, &user.1).await,
        }
    }

    async fn check(&mut self) -> zbus::Result<DisplayCheck> {
        // All iterations share the caller's timeout. A login announced
        // during ListSessions can make the in-flight reply stale.
        loop {
            let status = self.snapshot().await?;
            if status != DisplayCheck::Ready {
                return Ok(status);
            }
            let mut recheck = false;
            while let Some(message) = poll_once(self.sources.signals.next()).await {
                let Some(message) = message else {
                    return Ok(DisplayCheck::SessionUnavailable);
                };
                match self.change(&message?) {
                    Change::Revoke => return Ok(DisplayCheck::SessionUnavailable),
                    Change::Recheck => recheck = true,
                    Change::Ignore => (),
                }
            }
            if !recheck {
                return Ok(DisplayCheck::Ready);
            }
        }
    }
}

#[cfg(test)]
mod tests;
