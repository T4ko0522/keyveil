//! Hyprland's read-only JSON commands on its instance socket.
use super::*;
use std::path::PathBuf;

pub(super) fn socket(runtime: &Path, signature: &str) -> io::Result<PathBuf> {
    if !runtime.is_absolute()
        || signature.is_empty()
        || !signature
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    {
        return Err(invalid());
    }
    Ok(runtime.join("hypr").join(signature).join(".socket.sock"))
}

// Only these commands may cross this read-only interface.
pub(super) enum Query {
    Monitors,
    Clients,
    Devices,
}
pub(super) fn query(path: &Path, command: Query) -> io::Result<Value> {
    let mut stream = connect(path)?;
    stream.write_all(match command {
        Query::Monitors => b"j/monitors",
        Query::Clients => b"j/clients",
        Query::Devices => b"j/devices",
    })?;
    let mut bytes = Vec::new();
    stream.take(4 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err(invalid());
    }
    Ok(serde_json::from_slice(&bytes)?)
}
#[derive(PartialEq)]
enum Workspace<'a> {
    Address(&'a str),
    Id(i64),
}
impl<'a> Workspace<'a> {
    fn read(value: &'a Value) -> io::Result<Self> {
        if let Some(address) = value.get("address") {
            return address
                .as_str()
                .filter(|address| !address.is_empty())
                .map(Self::Address)
                .ok_or_else(invalid);
        }
        value["id"].as_i64().map(Self::Id).ok_or_else(invalid)
    }
    fn special(value: &'a Value) -> io::Result<Option<Self>> {
        if value.get("address").is_some() {
            if value["address"] == "" && value["type"] == "" && value["name"] == "" {
                return Ok(None);
            }
        } else if value["id"] == 0 {
            return Ok(None);
        }
        Self::read(value).map(Some)
    }
    fn matches(&self, other: &Self) -> io::Result<bool> {
        match (self, other) {
            (Self::Address(a), Self::Address(b)) => Ok(a == b),
            (Self::Id(a), Self::Id(b)) => Ok(a == b),
            _ => Err(invalid()),
        }
    }
}
pub(super) fn snapshot(monitors: &Value, clients: &Value) -> io::Result<Snapshot> {
    let mut result = Snapshot::default();
    let mut monitor_ids = std::collections::BTreeSet::new();
    let clients = clients.as_array().ok_or_else(invalid)?;
    for monitor in monitors.as_array().ok_or_else(invalid)? {
        let name = monitor["name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .ok_or_else(invalid)?;
        let id = monitor["id"].as_i64().ok_or_else(invalid)?;
        if !monitor_ids.insert(id) {
            return Err(invalid());
        }
        let workspace = Workspace::read(&monitor["activeWorkspace"])?;
        let special = Workspace::special(&monitor["specialWorkspace"])?;
        if monitor["focused"].as_bool().ok_or_else(invalid)? {
            if result.focused_output.is_some() {
                return Err(invalid());
            }
            result.focused_output = Some(name.to_owned());
        }
        let mut fullscreen = Some(false);
        for client in clients {
            if client["monitor"].as_i64().ok_or_else(invalid)? != id {
                continue;
            }
            let mapped = client["mapped"].as_bool().ok_or_else(invalid)?;
            let hidden = client["hidden"].as_bool().ok_or_else(invalid)?;
            if !mapped || hidden {
                continue;
            }
            let current = Workspace::read(&client["workspace"])?;
            let visible = workspace.matches(&current)?
                || special
                    .as_ref()
                    .map(|special| special.matches(&current))
                    .transpose()?
                    .unwrap_or(false);
            if !visible {
                continue;
            }
            match client["fullscreen"].as_u64() {
                Some(0 | 1) => (),
                Some(2 | 3) => {
                    fullscreen = Some(true);
                    break;
                }
                _ => fullscreen = None,
            }
        }
        if result.outputs.insert(name.to_owned(), fullscreen).is_some() {
            return Err(invalid());
        }
    }
    Ok(result)
}
pub(super) fn layout(value: &Value) -> Option<String> {
    let mut result: Option<&str> = None;
    for keyboard in value["keyboards"].as_array()? {
        let name = keyboard["active_keymap"]
            .as_str()
            .filter(|s| !s.is_empty())?;
        if result.is_some_and(|previous| previous != name) {
            return None;
        }
        result = Some(name);
    }
    result.map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn malformed_client_monitor_never_claims_no_fullscreen_window() {
        let monitors = json!([{"name":"DP-1","id":0,"focused":true,
            "activeWorkspace":{"id":1},"specialWorkspace":{"id":0}}]);
        let mut clients =
            json!([{"workspace":{"id":1},"mapped":true,"hidden":false,"fullscreen":2}]);
        assert!(snapshot(&monitors, &clients).is_err());
        for monitor in [json!(null), json!("0"), json!({})] {
            clients[0]["monitor"] = monitor;
            assert!(snapshot(&monitors, &clients).is_err());
        }
        // A client can belong to an output absent from this monitor snapshot.
        clients[0]["monitor"] = json!(-1);
        assert_eq!(
            snapshot(&monitors, &clients).unwrap().outputs["DP-1"],
            Some(false)
        );
    }

    #[test]
    fn monitor_identity_must_be_unique_without_requiring_keyboard_focus() {
        let mut monitors = json!([
            {"name":"DP-1","id":0,"focused":false,"activeWorkspace":{"id":1},"specialWorkspace":{"id":0}},
            {"name":"DP-2","id":1,"focused":false,"activeWorkspace":{"id":2},"specialWorkspace":{"id":0}}
        ]);
        let state = snapshot(&monitors, &json!([])).unwrap();
        assert_eq!(state.focused_output, None);
        assert_eq!(state.outputs.len(), 2);
        monitors[1]["id"] = json!(0);
        assert!(snapshot(&monitors, &json!([])).is_err());
    }
    #[test]
    fn workspace_addresses_match_current_hyprland_replies() {
        let mut monitors = json!([{"name":"WAYLAND-1","id":0,"focused":true,
            "activeWorkspace":{"address":"1","id":1,"type":"normal","name":"1"},
            "specialWorkspace":{"address":"","type":"","name":""}}]);
        assert_eq!(
            snapshot(&monitors, &json!([])).unwrap().outputs["WAYLAND-1"],
            Some(false)
        );
        let mut clients = json!([{"monitor":0,"workspace":{"address":"1","id":1,"type":"normal","name":"1"},
            "mapped":true,"hidden":false,"fullscreen":2}]);
        assert_eq!(
            snapshot(&monitors, &clients).unwrap().outputs["WAYLAND-1"],
            Some(true)
        );
        for (value, expected) in [
            (json!(0), Some(false)),
            (json!(1), Some(false)),
            (json!(3), Some(true)),
            (json!(null), None),
        ] {
            clients[0]["fullscreen"] = value;
            assert_eq!(
                snapshot(&monitors, &clients).unwrap().outputs["WAYLAND-1"],
                expected
            );
        }
        clients[0]["fullscreen"] = json!(2);
        clients[0]["workspace"] =
            json!({"address":"special:test","type":"special","name":"special:test"});
        assert_eq!(
            snapshot(&monitors, &clients).unwrap().outputs["WAYLAND-1"],
            Some(false)
        );
        monitors[0]["specialWorkspace"] = clients[0]["workspace"].clone();
        assert_eq!(
            snapshot(&monitors, &clients).unwrap().outputs["WAYLAND-1"],
            Some(true)
        );
        monitors[0]["specialWorkspace"] = json!({"address":"","type":"","name":""});
        monitors[0]["activeWorkspace"] =
            json!({"address":"name:code","type":"named","name":"code"});
        clients[0]["workspace"] = monitors[0]["activeWorkspace"].clone();
        assert_eq!(
            snapshot(&monitors, &clients).unwrap().outputs["WAYLAND-1"],
            Some(true)
        );
        clients[0]["workspace"] =
            json!({"address":"name:code-other","type":"named","name":"code-other"});
        assert_eq!(
            snapshot(&monitors, &clients).unwrap().outputs["WAYLAND-1"],
            Some(false)
        );
    }

    #[test]
    fn unknown_workspace_identity_never_claims_no_fullscreen_window() {
        let mut monitors = json!([{"name":"DP-1","id":0,"focused":true,
            "activeWorkspace":{"address":"1","id":1,"type":"normal","name":"1"},
            "specialWorkspace":{"address":"","type":"","name":""}}]);
        for workspace in [
            json!({}),
            json!({"address":42}),
            json!({"address":"","id":1}),
            json!({"id":1}),
        ] {
            let clients = json!([{"monitor":0,"workspace":workspace,"mapped":true,"hidden":false,"fullscreen":2}]);
            assert!(snapshot(&monitors, &clients).is_err());
        }
        for special in [
            json!({}),
            json!({"address":""}),
            json!({"address":"","name":"special:test","type":"special"}),
        ] {
            monitors[0]["specialWorkspace"] = special;
            assert!(snapshot(&monitors, &json!([])).is_err());
        }
    }
    #[test]
    fn fullscreen_is_limited_to_visible_workspaces_and_internal_fullscreen() {
        let monitors = json!([
            {"name":"DP-1","id":0,"focused":true,"activeWorkspace":{"id":1},"specialWorkspace":{"id":-99}},
            {"name":"DP-2","id":1,"focused":false,"activeWorkspace":{"id":2},"specialWorkspace":{"id":0}}
        ]);
        let clients = json!([
            {"monitor":0,"workspace":{"id":3},"mapped":true,"hidden":false,"fullscreen":2},
            {"monitor":1,"workspace":{"id":2},"mapped":true,"hidden":false,"fullscreen":1},
            {"monitor":0,"workspace":{"id":-99},"mapped":true,"hidden":false,"fullscreen":2}
        ]);
        let state = snapshot(&monitors, &clients).unwrap();
        assert_eq!(state.focused_output.as_deref(), Some("DP-1"));
        assert_eq!(state.outputs["DP-1"], Some(true));
        assert_eq!(state.outputs["DP-2"], Some(false));
        assert!(snapshot(&json!([{"name":"DP-1"}]), &json!([])).is_err());
    }
    #[test]
    fn keyboards_require_an_unambiguous_nonempty_layout() {
        assert_eq!(
            layout(
                &json!({"keyboards":[{"active_keymap":"Japanese"},{"active_keymap":"Japanese"}]})
            ),
            Some("Japanese".into())
        );
        assert_eq!(
            layout(
                &json!({"keyboards":[{"active_keymap":"Japanese"},{"active_keymap":"English (US)"}]})
            ),
            None
        );
        assert_eq!(layout(&json!({"keyboards":[]})), None);
    }
    #[test]
    fn socket_reads_only_monitors_and_clients_and_bounds_waiting() {
        use std::{
            os::unix::net::UnixListener,
            sync::atomic::{AtomicU64, Ordering},
        };
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "keyveil-hyprland-{}-{}.sock",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let listener = UnixListener::bind(&path).unwrap();
        let worker = std::thread::spawn(move || {
            for (command, reply) in [
                (
                    "j/monitors",
                    json!([{"name":"DP-1","id":0,"focused":true,"activeWorkspace":{"id":1},"specialWorkspace":{"id":0}}]),
                ),
                ("j/clients", json!([])),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = vec![0; command.len()];
                stream.read_exact(&mut request).unwrap();
                assert_eq!(request, command.as_bytes());
                serde_json::to_writer(&mut stream, &reply).unwrap();
            }
            let (_stream, _) = listener.accept().unwrap();
            std::thread::sleep(Duration::from_millis(650));
        });
        let snapshot = Snapshot::from_hyprland_socket(&path).unwrap();
        assert_eq!(snapshot.focused_output.as_deref(), Some("DP-1"));
        assert_eq!(snapshot.outputs["DP-1"], Some(false));
        let before = std::time::Instant::now();
        assert!(Snapshot::from_hyprland_socket(&path).is_err());
        assert!(before.elapsed() < Duration::from_secs(2));
        worker.join().unwrap();
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn instance_cannot_escape_the_runtime_directory() {
        assert!(socket(Path::new("/run/user/1000"), "../other").is_err());
        assert!(socket(Path::new("relative"), "instance").is_err());
    }
}
