use std::{future::Future, time::Duration};

const BUDGET: Duration = Duration::from_millis(200);

pub(super) fn current(unit: &str) -> Option<String> {
    if !concrete_service(unit) {
        return None;
    }
    bounded(read(unit), BUDGET).flatten()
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
async fn read(unit: &str) -> Option<String> {
    let address = keyveil_core::host::local_bus(zbus::Address::system().ok()?).ok()?;
    let connection = zbus::connection::Builder::address(address)
        .ok()?
        .method_timeout(BUDGET)
        .build()
        .await
        .ok()?;
    let reply = connection
        .call_method(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            Some("org.freedesktop.systemd1.Manager"),
            "GetUnit",
            &(unit,),
        )
        .await
        .ok()?;
    let path: zbus::zvariant::OwnedObjectPath = reply.body().deserialize().ok()?;
    let reply = connection
        .call_method(
            Some("org.freedesktop.systemd1"),
            path.as_str(),
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.systemd1.Unit", "ActiveState"),
        )
        .await
        .ok()?;
    let value: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
    let state = String::try_from(value).ok()?;
    known_state(&state).then_some(state)
}
fn bounded<F: Future>(future: F, budget: Duration) -> Option<F::Output> {
    async_io::block_on(futures_lite::future::or(
        async { Some(future.await) },
        async {
            async_io::Timer::after(budget).await;
            None
        },
    ))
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
        assert_eq!(
            bounded(std::future::pending::<()>(), Duration::from_millis(20)),
            None
        );
        assert!(started.elapsed() >= Duration::from_millis(20));
        assert!(started.elapsed() < Duration::from_millis(200));
        assert_eq!(bounded(std::future::ready(42), BUDGET), Some(42));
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
