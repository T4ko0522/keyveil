//! Request-scoped subscriptions and the effect of each signal on the current display.
use super::{
    BUDGET, Binding, MANAGER, Monitor, PROPERTIES, ROOT, SERVICE, SESSION, SYSTEMD,
    SYSTEMD_SERVICE, SYSTEMD_UNIT, user,
};
use futures_lite::{StreamExt, future::poll_once};
use zbus::{Connection, MatchRule, Message, MessageStream, OwnedObjectPath};

pub(super) struct Subscriptions {
    pub(super) bus: Connection,
    pub(super) signals: futures_lite::stream::Boxed<zbus::Result<Message>>,
    pub(super) login_owner: String,
    pub(super) systemd_owner: String,
}

pub(super) enum Change {
    Ignore,
    Recheck,
    Revoke,
}

impl Subscriptions {
    pub(super) async fn begin(address: &str) -> zbus::Result<(Self, MessageStream)> {
        let bus = zbus::connection::Builder::address(address.parse::<zbus::Address>()?)
            .method_timeout(BUDGET)
            .build()
            .await?;
        // Filter before queueing. An unfiltered unit reload can fill the
        // signal queue and block the property replies needed to drain it.
        let capacity = std::num::NonZeroUsize::new(64);
        let signal = || MatchRule::builder().msg_type(zbus::message::Type::Signal);
        let ownership = |name: &str| {
            signal()
                .sender("org.freedesktop.DBus")
                .interface("org.freedesktop.DBus")
                .member("NameOwnerChanged")
                .arg(0, name.to_owned())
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
        let lookup = MessageStream::for_match_rule(login_rule, &bus, capacity).await?;
        Ok((
            Self {
                bus,
                login_owner,
                systemd_owner,
                signals: owners.boxed(),
            },
            lookup,
        ))
    }

    pub(super) async fn for_login(
        mut self,
        mut lookup: MessageStream,
        session: &OwnedObjectPath,
        foreground: Option<&user::Foreground>,
    ) -> zbus::Result<Self> {
        // Overlap the subscriptions so a lock during lookup cannot fall
        // between them. Other sessions must not fill the queue afterwards.
        let paths = [ROOT, session.as_str()]
            .into_iter()
            .chain(foreground.into_iter().flat_map(user::Foreground::paths));
        for path in paths {
            let rule = MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .sender(self.login_owner.as_str())
                .path(path)
                .build()?;
            let stream =
                MessageStream::for_match_rule(rule, &self.bus, Some(lookup.max_queued())).await?;
            self.signals = self.signals.or(stream).boxed();
        }
        let mut pending = Vec::new();
        while let Some(next) = poll_once(lookup.next()).await {
            if pending.len() >= lookup.max_queued().get() {
                return Err(zbus::Error::InvalidReply);
            }
            pending.push(next.ok_or(zbus::Error::InvalidReply)?);
        }
        self.signals = futures_lite::stream::iter(pending)
            .chain(self.signals)
            .boxed();
        Ok(self)
    }

    pub(super) async fn with_unit(mut self, unit: &OwnedObjectPath) -> zbus::Result<Self> {
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(self.systemd_owner.as_str())
            .path(unit.as_str())
            .interface(PROPERTIES)
            .member("PropertiesChanged")
            .build()?;
        let changes =
            MessageStream::for_match_rule(rule, &self.bus, std::num::NonZeroUsize::new(64)).await?;
        self.signals = self.signals.or(changes).boxed();
        Ok(self)
    }
}

impl Change {
    fn revoke_if(revoked: bool) -> Self {
        if revoked { Self::Revoke } else { Self::Ignore }
    }
}

impl Monitor {
    pub(super) fn change(&self, message: &Message) -> Change {
        let header = message.header();
        let sender = header.sender().map(|s| s.as_str());
        let interface = header.interface().map(|s| s.as_str());
        let member = header.member().map(|s| s.as_str());
        let path = header.path().map(|s| s.as_str());
        if sender == Some("org.freedesktop.DBus") && member == Some("NameOwnerChanged") {
            return Change::revoke_if(
                message
                    .body()
                    .deserialize::<(&str, &str, &str)>()
                    .map_or(true, |(name, _, _)| name == SERVICE || name == SYSTEMD),
            );
        }
        let properties = interface == Some(PROPERTIES) && member == Some("PropertiesChanged");
        if sender == Some(self.sources.login_owner.as_str()) {
            if path == Some(ROOT) && interface == Some(MANAGER) {
                match member {
                    Some("PrepareForSleep") => {
                        return Change::revoke_if(
                            message.body().deserialize::<bool>().unwrap_or(true),
                        );
                    }
                    Some("SessionRemoved")
                        if message
                            .body()
                            .deserialize::<(&str, OwnedObjectPath)>()
                            .map_or(true, |(_, path)| path == self.session) =>
                    {
                        return Change::Revoke;
                    }
                    // The manager provides no UID here. Only a shared user
                    // manager needs to know about changes to other logins.
                    Some("SessionNew" | "SessionRemoved")
                        if matches!(&self.binding,
                        Binding::User(peer) if matches!(peer.placement, user::Placement::UserManager)) =>
                    {
                        return Change::Recheck;
                    }
                    _ => (),
                }
            }
            if path == Some(ROOT) && properties {
                return Change::revoke_if(changed(
                    message,
                    MANAGER,
                    &["PreparingForSleep"],
                    |value| bool::try_from(value).ok() == Some(false),
                ));
            }
            if let Binding::User(peer) = &self.binding
                && peer.invalidates(message, &self.session)
            {
                return Change::Revoke;
            }
            if path == Some(self.session.as_str()) {
                if interface == Some(SESSION) && member == Some("Lock") {
                    return Change::Revoke;
                }
                if properties {
                    return Change::revoke_if(changed(
                        message,
                        SESSION,
                        &["Active", "LockedHint", "Type", "Remote", "User"],
                        |_| false,
                    ));
                }
            }
        }
        if let Binding::System(unit, pid) = &self.binding
            && sender == Some(self.sources.systemd_owner.as_str())
            && path == Some(unit.as_str())
            && properties
        {
            // daemon-reload republishes the same values for unchanged units.
            return Change::revoke_if(
                changed(message, SYSTEMD_SERVICE, &["MainPID"], |value| {
                    u32::try_from(value).ok() == Some(*pid)
                }) || changed(message, SYSTEMD_UNIT, &["ActiveState"], |value| {
                    <&str>::try_from(value).ok() == Some("active")
                }),
            );
        }
        Change::Ignore
    }
}

pub(super) fn changed(
    message: &Message,
    interface: &str,
    names: &[&str],
    unchanged: impl Fn(&zbus::OwnedVariant) -> bool,
) -> bool {
    type PropertiesChanged<'a> = (
        &'a str,
        std::collections::HashMap<&'a str, zbus::OwnedVariant>,
        Vec<&'a str>,
    );
    message
        .body()
        .deserialize::<PropertiesChanged<'_>>()
        .map_or(true, |(kind, values, invalidated)| {
            kind == interface
                && names.iter().any(|key| {
                    invalidated.contains(key) || values.get(key).is_some_and(|v| !unchanged(v))
                })
        })
}
