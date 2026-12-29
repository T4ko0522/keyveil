//! Bounded, read-only login-session status from the system bus.
mod display;
pub use display::{DisplaySession, DisplayTarget};
use keyveil_core::host::bus_with_timeout;
use std::time::Duration;
const BUDGET: Duration = Duration::from_millis(500);

pub const SERVICE: &str = "org.freedesktop.login1";
pub const ROOT: &str = "/org/freedesktop/login1";
pub const MANAGER: &str = "org.freedesktop.login1.Manager";
pub const SESSION: &str = "org.freedesktop.login1.Session";

/// None means the session could not be inspected within 500 ms.
/// Only an active session with an explicit unlocked hint returns Some(true).
pub fn session_active() -> Option<bool> {
    let session = std::env::var("XDG_SESSION_ID").ok()?;
    bus_with_timeout(read(&session), BUDGET).ok()
}

async fn read(session: &str) -> zbus::Result<bool> {
    let address = keyveil_core::host::local_bus(zbus::Address::system()?)?;
    let connection = zbus::connection::Builder::address(address)
        .method_timeout(BUDGET)
        .build()
        .await?;
    let manager = zbus::Proxy::new(&connection, SERVICE, ROOT, MANAGER).await?;
    let path: zbus::OwnedObjectPath = manager.call("GetSession", &(session,)).await?;
    let session = zbus::Proxy::new(&connection, SERVICE, path, SESSION).await?;
    let active: bool = session.get_property("Active").await?;
    let locked: bool = session.get_property("LockedHint").await?;
    Ok(active && !locked)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timeout_cancels_a_pending_snapshot() {
        let started = std::time::Instant::now();
        assert!(
            bus_with_timeout(
                std::future::pending::<zbus::Result<bool>>(),
                Duration::from_millis(10)
            )
            .is_err()
        );
        assert!(started.elapsed() < Duration::from_millis(500));
    }
    #[test]
    fn completed_read_keeps_its_value() {
        for value in [false, true] {
            assert_eq!(
                bus_with_timeout(async { Ok(value) }, BUDGET).unwrap(),
                value
            );
        }
    }
}
