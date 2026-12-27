use keyveil_core::host::bus_with_timeout;
use std::time::Duration;

const BUDGET: Duration = Duration::from_millis(200);

pub(super) fn current(unit: &str) -> Option<String> {
    if !concrete_service(unit) {
        return None;
    }
    bus_with_timeout(read(unit), BUDGET)
        .ok()
        .filter(|state| known_state(state))
}
fn concrete_service(unit: &str) -> bool {
    let Some(base) = unit.strip_suffix(".service") else {
        return false;
    };
    if base.starts_with('-')
        || base.is_empty()
        || unit.len() > 255
        || !base
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-.:@".contains(&byte))
    {
        return false;
    }
    if let Some((prefix, instance)) = base.split_once('@') {
        !prefix.is_empty() && !instance.is_empty() && !instance.contains('@')
    } else {
        true
    }
}
fn known_state(state: &str) -> bool {
    matches!(
        state,
        "active"
            | "reloading"
            | "refreshing"
            | "inactive"
            | "failed"
            | "activating"
            | "deactivating"
            | "maintenance"
    )
}
async fn read(unit: &str) -> zbus::Result<String> {
    let address = keyveil_core::host::local_bus(zbus::Address::system()?)?;
    let connection = zbus::connection::Builder::address(address)
        .method_timeout(BUDGET)
        .build()
        .await?;
    let reply = connection
        .call_method(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            Some("org.freedesktop.systemd1.Manager"),
            "GetUnit",
            &(unit,),
        )
        .await?;
    let path: zbus::OwnedObjectPath = reply.body().deserialize()?;
    let reply = connection
        .call_method(
            Some("org.freedesktop.systemd1"),
            path.as_str(),
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.systemd1.Unit", "ActiveState"),
        )
        .await?;
    let value: zbus::OwnedVariant = reply.body().deserialize()?;
    String::try_from(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    #[test]
    fn accepts_concrete_services_and_rejects_paths_templates_and_patterns() {
        for name in [
            "dbus.service",
            "sshd@instance.service",
            "dbus-org.freedesktop.resolve1.service",
        ] {
            assert!(concrete_service(name));
        }
        for name in [
            "",
            ".service",
            "*.service",
            "-x.service",
            "/etc/a.service",
            "a/b.service",
            "foo@.service",
            "a.socket",
            "a\n.service",
            "a?b.service",
            "a\\x20.service",
            "a@@b.service",
        ] {
            assert!(!concrete_service(name));
            assert_eq!(current(name), None);
        }
    }
    #[test]
    fn only_known_active_states_are_returned() {
        assert!(known_state("active"));
        assert!(known_state("inactive"));
        assert!(!known_state("arbitrary contents"));
        assert!(!known_state("ActiveState=active"));
    }
    #[test]
    fn budget_includes_a_connection_that_never_completes() {
        let started = Instant::now();
        let pending = std::future::pending::<zbus::Result<()>>();
        assert!(bus_with_timeout(pending, Duration::from_millis(20)).is_err());
        assert!(started.elapsed() >= Duration::from_millis(20));
        assert!(started.elapsed() < Duration::from_millis(200));
        assert_eq!(bus_with_timeout(async { Ok(42) }, BUDGET).unwrap(), 42);
    }
    #[test]
    fn service_preview_uses_the_configured_local_bus() {
        const CHILD: &str = "KEYVEIL_TEST_LOCAL_SYSTEM_BUS";
        if std::env::var_os(CHILD).is_some() {
            assert_eq!(current("keyveil-probe.service"), None);
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bus");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("service_preview_uses_the_configured_local_bus")
            .env(CHILD, "1")
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                format!("unix:path={}", path.display()),
            )
            .status()
            .unwrap();
        assert!(result.success());
        assert!(listener.accept().is_ok(), "private bus was bypassed");
    }
    #[test]
    #[ignore = "reads only the already-loaded dbus.service on the real system bus"]
    fn reads_loaded_system_service_without_loading_or_changing_it() {
        assert_eq!(current("dbus.service").as_deref(), Some("active"));
    }
}
