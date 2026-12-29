//! P22 binds each request to a foreground login and a live Wayland peer.
use futures_lite::{StreamExt, future::poll_once};
use keyveil_core::host::bus_with_timeout;
use keyveil_daemon::logind::{MANAGER, ROOT, SERVICE, SESSION};
use nix::sys::socket::{getsockopt, sockopt::PeerPidfd};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::{
    collections::HashMap,
    os::{fd::OwnedFd, unix::net::UnixStream},
    time::Duration,
};
use zbus::{Connection, MatchRule, Message, MessageStream, OwnedObjectPath, OwnedVariant, Proxy};

const SEAT: &str = "org.freedesktop.login1.Seat";
const USER: &str = "org.freedesktop.login1.User";
const SYSTEMD: &str = "org.freedesktop.systemd1";
const BUDGET: Duration = Duration::from_secs(2);
type Session = (String, OwnedObjectPath);
type SessionRow = (String, u32, String, String, OwnedObjectPath);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Denied {
    WrongPlacement,
    Session,
    Notification,
    Peer,
    Unavailable,
}

type Verdict = Result<(), Denied>;

async fn proxy<'a>(
    bus: &Connection,
    owner: &'a str,
    path: &'a str,
    interface: &'a str,
) -> zbus::Result<Proxy<'a>> {
    zbus::proxy::Builder::new(bus)
        .destination(owner)
        .path(path)
        .interface(interface)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
}

fn changed(message: &Message, interface: &str, keys: &[&str]) -> bool {
    let body = message.body();
    let Ok((source, values, invalidated)) =
        body.deserialize::<(&str, HashMap<&str, OwnedVariant>, Vec<&str>)>()
    else {
        return true;
    };
    source == interface
        && keys
            .iter()
            .any(|key| values.contains_key(key) || invalidated.contains(key))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Placement {
    Session,
    UserManager,
}

impl Placement {
    fn accepts(self, unit: &str, scope: &str, manager: &str, seats: usize) -> bool {
        !unit.is_empty()
            && match self {
                Self::Session => unit == scope,
                Self::UserManager => unit == manager && seats == 1,
            }
    }
}

// A new subscription precedes each discovery. No keyveil service watches the
// system bus between requests, and no messages sent to other clients are read.
pub(super) struct Login {
    bus: Connection,
    changes: futures_lite::stream::Boxed<zbus::Result<Message>>,
    login: String,
    systemd: String,
    seat: OwnedObjectPath,
    session: Session,
    user: OwnedObjectPath,
    uid: u32,
}

impl Login {
    pub(super) fn begin(uid: u32) -> zbus::Result<Self> {
        bus_with_timeout(Self::subscribe(uid), BUDGET)
    }

    async fn subscribe(uid: u32) -> zbus::Result<Self> {
        let bus = zbus::connection::Builder::address(
            "unix:path=/run/dbus/system_bus_socket".parse::<zbus::Address>()?,
        )
        .method_timeout(BUDGET)
        .build()
        .await?;
        let signal = || MatchRule::builder().msg_type(zbus::message::Type::Signal);
        let owner = |name: &'static str| {
            signal()
                .sender("org.freedesktop.DBus")
                .interface("org.freedesktop.DBus")
                .member("NameOwnerChanged")
                .arg(0, name)
                .build()
        };
        let owners = MessageStream::for_match_rule(owner(SERVICE)?, &bus, None)
            .await?
            .or(MessageStream::for_match_rule(owner(SYSTEMD)?, &bus, None).await?);
        let dbus = zbus::fdo::DBusProxy::new(&bus).await?;
        let login = dbus.get_name_owner(SERVICE.try_into()?).await?.to_string();
        let systemd = dbus.get_name_owner(SYSTEMD.try_into()?).await?.to_string();
        let rule = signal()
            .sender(login.as_str())
            .path_namespace(ROOT)
            .build()?;
        let changes = owners
            .or(MessageStream::for_match_rule(rule, &bus, None).await?)
            .boxed();
        let manager = proxy(&bus, &login, ROOT, MANAGER).await?;
        let seat: OwnedObjectPath = manager.call("GetSeat", &("seat0",)).await?;
        let user = manager.call("GetUser", &(uid,)).await?;
        let session: Session = proxy(&bus, &login, seat.as_str(), SEAT)
            .await?
            .get_property("ActiveSession")
            .await?;
        if session.0.is_empty() {
            return Err(zbus::Error::InvalidReply);
        }
        Ok(Self {
            bus,
            changes,
            login,
            systemd,
            seat,
            session,
            user,
            uid,
        })
    }

    pub(super) fn bind(self, display: UnixStream, placement: Placement) -> Result<Request, Denied> {
        let peer = rustix::net::sockopt::socket_peercred(&display).map_err(|_| Denied::Peer)?;
        if peer.uid.as_raw() != self.uid {
            return Err(Denied::Peer);
        }
        let pidfd = getsockopt(&display, PeerPidfd).map_err(|_| Denied::Peer)?;
        let mut request = Request {
            login: self,
            placement,
            pidfd,
            display,
            verdict: Ok(()),
        };
        request.revalidate()?;
        Ok(request)
    }

    async fn check(&mut self, pidfd: &OwnedFd, placement: Placement) -> zbus::Result<Verdict> {
        let system = proxy(
            &self.bus,
            &self.systemd,
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
        )
        .await?;
        let (_, unit, _): (OwnedObjectPath, String, Vec<u8>) = system
            .call("GetUnitByPIDFD", &(zbus::Fd::from(pidfd),))
            .await?;
        let manager = proxy(&self.bus, &self.login, ROOT, MANAGER).await?;
        let seat = proxy(&self.bus, &self.login, self.seat.as_str(), SEAT).await?;
        let session = proxy(&self.bus, &self.login, self.session.1.as_str(), SESSION).await?;
        let user = proxy(&self.bus, &self.login, self.user.as_str(), USER).await?;
        let (uid, account): (u32, OwnedObjectPath) = session.get_property("User").await?;
        let (name, assigned): Session = session.get_property("Seat").await?;
        let scope: String = session.get_property("Scope").await?;
        let service: String = user.get_property("Service").await?;
        let logins: Vec<SessionRow> = manager.call("ListSessions", &()).await?;
        let seats = logins
            .iter()
            .filter(|(_, u, _, seat, _)| *u == self.uid && !seat.is_empty())
            .count();

        if !placement.accepts(&unit, &scope, &service, seats) {
            return Ok(Err(Denied::WrongPlacement));
        }
        if uid != self.uid
            || account != self.user
            || name != "seat0"
            || assigned != self.seat
            || seat.get_property::<Session>("ActiveSession").await? != self.session
            || user.get_property::<Session>("Display").await? != self.session
            || session.get_property::<String>("Id").await? != self.session.0
            || session.get_property::<String>("Class").await? != "user"
            || session.get_property::<String>("Type").await? != "wayland"
            || session.get_property::<String>("State").await? != "active"
            || !session.get_property::<bool>("Active").await?
            || session.get_property::<bool>("Remote").await?
            || session.get_property::<bool>("LockedHint").await?
            || manager.get_property::<bool>("PreparingForSleep").await?
        {
            return Ok(Err(Denied::Session));
        }

        while let Some(message) = poll_once(self.changes.next()).await {
            let message = message.ok_or(zbus::Error::InvalidReply)??;
            if self.revokes(&message) {
                return Ok(Err(Denied::Notification));
            }
        }
        Ok(Ok(()))
    }

    fn revokes(&self, message: &Message) -> bool {
        let header = message.header();
        let path = header.path().map(|p| p.as_str());
        let member = header.member().map(|m| m.as_str());
        match (path, member) {
            (_, Some("NameOwnerChanged")) => true,
            (Some(ROOT), Some("PrepareForSleep")) => {
                message.body().deserialize::<bool>().unwrap_or(true)
            }
            (Some(ROOT), Some("SeatRemoved" | "SessionRemoved")) => message
                .body()
                .deserialize::<Session>()
                .map_or(true, |(_, p)| p == self.session.1 || p == self.seat),
            (Some(p), Some("Lock")) => p == self.session.1.as_str(),
            (Some(p), Some("PropertiesChanged")) if p == self.seat.as_str() => {
                changed(message, SEAT, &["ActiveSession"])
            }
            (Some(p), Some("PropertiesChanged")) if p == self.user.as_str() => {
                changed(message, USER, &["Display", "Service"])
            }
            (Some(p), Some("PropertiesChanged")) if p == self.session.1.as_str() => changed(
                message,
                SESSION,
                &[
                    "User",
                    "Seat",
                    "Id",
                    "Scope",
                    "Type",
                    "Class",
                    "Remote",
                    "Active",
                    "State",
                    "LockedHint",
                ],
            ),
            _ => false,
        }
    }
}

pub(super) struct Request {
    login: Login,
    placement: Placement,
    pidfd: OwnedFd,
    display: UnixStream,
    verdict: Verdict,
}

impl Request {
    // The probe checks at the handoff boundary. A later unlock cannot revive
    // this request, even when both signals arrived between two checks.
    pub(super) fn revalidate(&mut self) -> Verdict {
        self.verdict?;
        self.verdict = bus_with_timeout(self.login.check(&self.pidfd, self.placement), BUDGET)
            .unwrap_or(Err(Denied::Unavailable));
        let mut fds = [
            PollFd::new(&self.display, PollFlags::RDHUP),
            PollFd::new(&self.pidfd, PollFlags::IN),
        ];
        if poll(
            &mut fds,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            }),
        ) != Ok(0)
        {
            self.verdict = Err(Denied::Peer);
        }
        self.verdict
    }

    pub(super) fn handoff(&mut self) -> Result<OwnedFd, Denied> {
        self.revalidate()?;
        self.display
            .try_clone()
            .map(OwnedFd::from)
            .map_err(|_| Denied::Peer)
    }

    // Fault injection is limited to this probe's own connection.
    pub(super) fn disconnect_bus(&self) {
        zbus::block_on(self.login.bus.clone().close()).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_change_or_invalidation_cannot_be_undone_by_a_later_snapshot() {
        let signal = |key: &str, invalidated: &str| {
            let properties = HashMap::from([(key, OwnedVariant::from(false))]);
            Message::signal(
                "/test",
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
            )
            .build(&("session", properties, vec![invalidated]))
            .unwrap()
        };
        let keys = ["Active", "LockedHint"];
        assert!(changed(&signal("Active", "IdleHint"), "session", &keys));
        assert!(changed(&signal("IdleHint", "LockedHint"), "session", &keys));
        assert!(!changed(&signal("IdleHint", "Timestamp"), "session", &keys));
        assert!(!changed(&signal("Active", "LockedHint"), "seat", &keys));
    }

    #[test]
    fn never_switch_to_another_placement_when_the_selected_one_fails() {
        let scope = "session-7.scope";
        let service = "user@1100.service";
        assert!(Placement::Session.accepts(scope, scope, service, 1));
        assert!(!Placement::Session.accepts(service, scope, service, 1));
        assert!(!Placement::UserManager.accepts(scope, scope, service, 1));
        assert!(Placement::UserManager.accepts(service, scope, service, 1));
        assert!(!Placement::UserManager.accepts(service, scope, service, 2));
        assert!(!Placement::UserManager.accepts(service, scope, service, 0));
        assert!(!Placement::Session.accepts("session-8.scope", scope, service, 1));
        assert!(!Placement::UserManager.accepts("", scope, "", 1));
    }
}
