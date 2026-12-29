//! Bind the connected Wayland peer to one foreground login for this request.
use super::{
    DisplayCheck, MANAGER, Monitor, PROPERTIES, ROOT, SESSION, SYSTEMD_MANAGER, SYSTEMD_ROOT,
    Subscriptions, changed, proxy,
};
use std::os::fd::OwnedFd;
use zbus::{Message, OwnedObjectPath, Proxy};

const SEAT: &str = "org.freedesktop.login1.Seat";
const USER: &str = "org.freedesktop.login1.User";
const LOCAL: &str = "seat0";
type Session = (String, OwnedObjectPath);
type LoginRow = (String, u32, String, String, OwnedObjectPath);

#[derive(Clone, Copy)]
pub(super) enum Placement {
    Session,
    UserManager,
}

impl Placement {
    pub(super) fn parse(value: &str) -> Result<Self, &'static str> {
        match value {
            "session" => Ok(Self::Session),
            "user-manager" => Ok(Self::UserManager),
            _ => Err("invalid-configuration"),
        }
    }
}

pub(super) struct Foreground {
    seat: OwnedObjectPath,
    id: String,
    account: OwnedObjectPath,
}

impl Foreground {
    pub(super) fn paths(&self) -> [&str; 2] {
        [self.seat.as_str(), self.account.as_str()]
    }

    pub(super) async fn identify(
        sources: &Subscriptions,
        uid: u32,
    ) -> zbus::Result<(OwnedObjectPath, Self)> {
        let login = &sources.login_owner;
        let manager = proxy(&sources.bus, login, ROOT, MANAGER).await?;
        let seat: OwnedObjectPath = manager.call("GetSeat", &(LOCAL,)).await?;
        let account = manager.call("GetUser", &(uid,)).await?;
        let (id, session): Session = proxy(&sources.bus, login, seat.as_str(), SEAT)
            .await?
            .get_property("ActiveSession")
            .await?;
        if id.is_empty() {
            return Err(zbus::Error::InvalidReply);
        }
        Ok((session, Self { seat, id, account }))
    }
}

pub(super) struct Peer {
    pub(super) foreground: Foreground,
    pub(super) placement: Placement,
    pub(super) process: OwnedFd,
}

impl Peer {
    // Ask the system manager about the original socket peer's pidfd on every check.
    pub(super) async fn check(
        &self,
        monitor: &Monitor,
        session: &Proxy<'_>,
        account: &OwnedObjectPath,
    ) -> zbus::Result<DisplayCheck> {
        let foreground = &self.foreground;
        let sources = &monitor.sources;
        let login = &sources.login_owner;
        let bus = &sources.bus;
        let seat = proxy(bus, login, foreground.seat.as_str(), SEAT).await?;
        let user = proxy(bus, login, foreground.account.as_str(), USER).await?;
        let active: Session = seat.get_property("ActiveSession").await?;
        let assigned: Session = session.get_property("Seat").await?;
        if account != &foreground.account
            || assigned.0 != LOCAL
            || assigned.1 != foreground.seat
            || active.0 != foreground.id
            || active.1 != monitor.session
            || user.get_property::<Session>("Display").await? != active
            || session.get_property::<String>("Id").await? != foreground.id
            || session.get_property::<String>("Class").await? != "user"
            || session.get_property::<String>("State").await? != "active"
        {
            return Ok(DisplayCheck::SessionUnavailable);
        }
        let system = proxy(bus, &sources.systemd_owner, SYSTEMD_ROOT, SYSTEMD_MANAGER).await?;
        type Unit = (OwnedObjectPath, String, Vec<u8>);
        let Ok((_, unit, _)) = system
            .call::<_, _, Unit>("GetUnitByPIDFD", &(zbus::Fd::from(&self.process),))
            .await
        else {
            return Ok(DisplayCheck::UnitUnavailable);
        };
        if unit.is_empty() {
            return Ok(DisplayCheck::UnitUnavailable);
        }
        let expected: String = match self.placement {
            Placement::Session => session.get_property("Scope").await?,
            Placement::UserManager => user.get_property("Service").await?,
        };
        if unit != expected {
            return Ok(DisplayCheck::PlacementMismatch);
        }
        if matches!(self.placement, Placement::UserManager) {
            // A user manager is shared across logins. Only accept it
            // when the foreground is the sole seated login.
            let manager = proxy(bus, login, ROOT, MANAGER).await?;
            let sessions: Vec<LoginRow> = manager.call("ListSessions", &()).await?;
            let mut seated = sessions
                .iter()
                .filter(|(_, uid, _, seat, _)| *uid == monitor.uid && !seat.is_empty());
            let Some((id, _, _, seat, path)) = seated.next() else {
                return Ok(DisplayCheck::SessionUnavailable);
            };
            if seated.next().is_some() {
                return Ok(DisplayCheck::AmbiguousSession);
            }
            if *id != foreground.id || seat != LOCAL || *path != monitor.session {
                return Ok(DisplayCheck::SessionUnavailable);
            }
        }
        Ok(DisplayCheck::Ready)
    }

    pub(super) fn invalidates(&self, message: &Message, session: &OwnedObjectPath) -> bool {
        let header = message.header();
        let path = header.path().map(|p| p.as_str());
        let interface = header.interface().map(|i| i.as_str());
        let member = header.member().map(|m| m.as_str());
        if path == Some(ROOT) && interface == Some(MANAGER) {
            return match member {
                Some("SeatRemoved") => message
                    .body()
                    .deserialize::<(&str, OwnedObjectPath)>()
                    .map_or(true, |(_, seat)| seat == self.foreground.seat),
                Some("UserRemoved") => message
                    .body()
                    .deserialize::<(u32, OwnedObjectPath)>()
                    .map_or(true, |(_, user)| user == self.foreground.account),
                _ => false,
            };
        }
        if interface != Some(PROPERTIES) || member != Some("PropertiesChanged") {
            return false;
        }
        (path == Some(self.foreground.seat.as_str())
            && changed(message, SEAT, &["ActiveSession"], |_| false))
            || (path == Some(self.foreground.account.as_str())
                && changed(message, USER, &["Display", "Service"], |_| false))
            || (path == Some(session.as_str())
                && changed(
                    message,
                    SESSION,
                    &["Id", "Seat", "Class", "State", "Scope"],
                    |_| false,
                ))
    }
}
