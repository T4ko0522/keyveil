//! Read-only compositor state used to choose a request's output.
mod capabilities;
mod fullscreen;
pub use capabilities::{Capabilities, capabilities};
mod hyprland;
pub mod layout;
use crate::{Overlay, Theme};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MonitorSettings {
    pub scale: Option<f32>,
    pub width: Option<f32>,
    pub font_size: Option<f32>,
    pub hide_on_fullscreen: Option<bool>,
}
impl MonitorSettings {
    pub(crate) fn valid(&self) -> bool {
        self.scale.is_none_or(|v| Theme::SCALE_RANGE.contains(&v))
            && self.width.is_none_or(|v| (380.0..=1200.0).contains(&v))
            && self.font_size.is_none_or(|v| (8.0..=20.0).contains(&v))
    }
}
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub focused_output: Option<String>,
    /// None means the compositor cannot report fullscreen state.
    pub outputs: BTreeMap<String, Option<bool>>,
}
#[derive(Clone, Debug)]
pub struct ResolvedOverlay {
    pub scale: f32,
    pub output: Option<String>,
    pub width: f32,
    pub font_size: f32,
    pub hide_on_fullscreen: bool,
    pub hidden: bool,
}
impl Overlay {
    pub fn resolve(&self, snapshot: &Snapshot, theme: &Theme) -> ResolvedOverlay {
        let output = self
            .output
            .as_ref()
            .filter(|o| snapshot.outputs.contains_key(*o))
            .cloned()
            .or_else(|| {
                self.follow_active_output
                    .then(|| snapshot.focused_output.clone())
                    .flatten()
            });
        let settings = output.as_ref().and_then(|o| self.monitors.get(o));
        let hide = settings
            .and_then(|s| s.hide_on_fullscreen)
            .unwrap_or(self.hide_on_fullscreen);
        let fullscreen = output
            .as_ref()
            .or(snapshot.focused_output.as_ref())
            .and_then(|o| snapshot.outputs.get(o))
            .copied()
            .flatten();
        ResolvedOverlay {
            scale: settings.and_then(|s| s.scale).unwrap_or(theme.scale),
            output,
            width: settings.and_then(|s| s.width).unwrap_or(theme.width),
            font_size: settings
                .and_then(|s| s.font_size)
                .unwrap_or(theme.font_size),
            hide_on_fullscreen: hide,
            hidden: hide && fullscreen != Some(false),
        }
    }
}
fn connect(path: &Path) -> io::Result<UnixStream> {
    let stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_millis(300)))?;
    stream.set_write_timeout(Some(Duration::from_millis(300)))?;
    Ok(stream)
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid compositor reply")
}
fn niri(path: &Path, request: &str) -> io::Result<Value> {
    let mut stream = connect(path)?;
    serde_json::to_writer(&mut stream, request)?;
    stream.write_all(b"\n")?;
    let mut bytes = Vec::new();
    BufReader::new(stream)
        .take(4 * 1024 * 1024)
        .read_until(b'\n', &mut bytes)?;
    let reply: Value = serde_json::from_slice(&bytes)?;
    reply
        .get("Ok")
        .and_then(|v| v.get(request))
        .cloned()
        .ok_or_else(invalid)
}
fn sway(path: &Path, kind: u32) -> io::Result<Value> {
    let mut stream = connect(path)?;
    stream.write_all(b"i3-ipc")?;
    stream.write_all(&0u32.to_ne_bytes())?;
    stream.write_all(&kind.to_ne_bytes())?;
    let mut header = [0; 14];
    stream.read_exact(&mut header)?;
    if &header[..6] != b"i3-ipc" || u32::from_ne_bytes(header[10..14].try_into().unwrap()) != kind {
        return Err(invalid());
    }
    let len = u32::from_ne_bytes(header[6..10].try_into().unwrap()) as usize;
    if len > 4 * 1024 * 1024 {
        return Err(invalid());
    }
    let mut bytes = vec![0; len];
    stream.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}
#[derive(Debug, PartialEq, Eq)]
enum Endpoint {
    Niri(PathBuf),
    Sway(PathBuf),
    Hyprland(PathBuf),
}
#[cfg(test)]
mod endpoint_tests {
    use super::*;
    fn select(values: &[(&str, &str)]) -> io::Result<Endpoint> {
        Endpoint::from_env(|key| {
            values
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, value)| (*value).into())
        })
    }
    #[test]
    fn ambiguous_session_never_selects_an_inherited_socket() {
        for values in [
            vec![("NIRI_SOCKET", "/tmp/niri"), ("SWAYSOCK", "/tmp/sway")],
            vec![
                ("NIRI_SOCKET", "/tmp/niri"),
                ("HYPRLAND_INSTANCE_SIGNATURE", "test"),
            ],
            vec![
                ("SWAYSOCK", "/tmp/sway"),
                ("HYPRLAND_INSTANCE_SIGNATURE", "test"),
            ],
        ] {
            assert!(select(&values).is_err());
        }
    }
    #[test]
    fn a_single_absolute_endpoint_is_selected_without_desktop_labels() {
        assert_eq!(
            select(&[("NIRI_SOCKET", "/tmp/niri")]).unwrap(),
            Endpoint::Niri("/tmp/niri".into())
        );
        assert_eq!(
            select(&[("SWAYSOCK", "/tmp/sway")]).unwrap(),
            Endpoint::Sway("/tmp/sway".into())
        );
        assert_eq!(
            select(&[
                ("HYPRLAND_INSTANCE_SIGNATURE", "test"),
                ("XDG_RUNTIME_DIR", "/tmp/runtime")
            ])
            .unwrap(),
            Endpoint::Hyprland("/tmp/runtime/hypr/test/.socket.sock".into())
        );
    }
    #[test]
    fn missing_or_relative_endpoints_are_rejected() {
        for values in [
            vec![],
            vec![("NIRI_SOCKET", "")],
            vec![("SWAYSOCK", "relative")],
            vec![("NIRI_SOCKET", "relative")],
            vec![("HYPRLAND_INSTANCE_SIGNATURE", "test")],
        ] {
            assert!(select(&values).is_err());
        }
    }
}
impl Endpoint {
    fn current() -> io::Result<Self> {
        Self::from_env(|key| std::env::var_os(key))
    }
    fn from_env(mut env: impl FnMut(&str) -> Option<std::ffi::OsString>) -> io::Result<Self> {
        // Nested sessions can inherit another compositor's socket and desktop label.
        // Resolve the ambiguity before opening any connection, including layout queries.
        let niri = env("NIRI_SOCKET");
        let sway = env("SWAYSOCK");
        let hyprland = env("HYPRLAND_INSTANCE_SIGNATURE");
        if [niri.is_some(), sway.is_some(), hyprland.is_some()]
            .into_iter()
            .filter(|present| *present)
            .count()
            > 1
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "multiple compositor endpoints configured",
            ));
        }
        let absolute = |path: std::ffi::OsString| -> io::Result<PathBuf> {
            let path = PathBuf::from(path);
            if !path.is_absolute() {
                return Err(invalid());
            }
            Ok(path)
        };
        if let Some(path) = niri {
            return Ok(Self::Niri(absolute(path)?));
        }
        if let Some(path) = sway {
            return Ok(Self::Sway(absolute(path)?));
        }
        if let Some(signature) = hyprland {
            let runtime = env("XDG_RUNTIME_DIR").ok_or_else(invalid)?;
            return Ok(Self::Hyprland(hyprland::socket(
                Path::new(&runtime),
                signature.to_str().ok_or_else(invalid)?,
            )?));
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "compositor socket unavailable",
        ))
    }
}
/// Validate session settings without connecting to a compositor or exposing socket paths.
pub fn configured_compositor() -> io::Result<&'static str> {
    Ok(match Endpoint::current()? {
        Endpoint::Niri(_) => "niri",
        Endpoint::Sway(_) => "sway",
        Endpoint::Hyprland(_) => "hyprland",
    })
}
impl Snapshot {
    pub fn current() -> io::Result<Self> {
        match Endpoint::current()? {
            Endpoint::Niri(path) => {
                let mut snapshot = Self::from_niri_socket(&path)?;
                if let Ok(fullscreen) = fullscreen::read() {
                    for (name, value) in &mut snapshot.outputs {
                        *value = fullscreen.get(name).copied().flatten();
                    }
                }
                Ok(snapshot)
            }
            Endpoint::Sway(path) => Self::from_sway_socket(&path),
            Endpoint::Hyprland(path) => Self::from_hyprland_socket(&path),
        }
    }
    pub fn from_hyprland_socket(path: &Path) -> io::Result<Self> {
        hyprland::snapshot(
            &hyprland::query(path, hyprland::Query::Monitors)?,
            &hyprland::query(path, hyprland::Query::Clients)?,
        )
    }
    pub fn from_niri_socket(path: &Path) -> io::Result<Self> {
        let outputs = niri(path, "Outputs")?;
        let focused = niri(path, "FocusedOutput")?;
        Ok(Self {
            focused_output: focused["name"].as_str().map(str::to_owned),
            outputs: outputs
                .as_object()
                .ok_or_else(invalid)?
                .iter()
                .filter(|(_, v)| !v["logical"].is_null())
                .map(|(key, _)| (key.clone(), None))
                .collect(),
        })
    }
    pub fn from_sway_socket(path: &Path) -> io::Result<Self> {
        Self::from_sway_values(&sway(path, 3)?, &sway(path, 1)?, &sway(path, 4)?)
    }
    fn from_sway_values(outputs: &Value, workspaces: &Value, tree: &Value) -> io::Result<Self> {
        let mut state = Self::default();
        for output in outputs.as_array().ok_or_else(invalid)? {
            if output["active"] == true {
                let name = output["name"].as_str().ok_or_else(invalid)?.to_owned();
                if output["focused"] == true {
                    state.focused_output = Some(name.clone());
                }
                state.outputs.insert(name, Some(false));
            }
        }
        let visible = workspaces.as_array().ok_or_else(invalid)?;
        fn visit(
            node: &Value,
            output: Option<&str>,
            visible: &[Value],
            states: &mut BTreeMap<String, Option<bool>>,
        ) {
            let output = if node["type"] == "output" {
                node["name"].as_str()
            } else {
                output
            };
            if node["type"] == "workspace"
                && !visible
                    .iter()
                    .any(|w| w["visible"] == true && w["name"] == node["name"])
            {
                return;
            }
            // Sway also sets fullscreen_mode=1 on ordinary workspaces.
            if matches!(node["type"].as_str(), Some("con" | "floating_con")) {
                match node["fullscreen_mode"].as_u64() {
                    Some(2) => states.values_mut().for_each(|v| *v = Some(true)),
                    Some(1) => {
                        if let Some(state) = output.and_then(|o| states.get_mut(o)) {
                            *state = Some(true);
                        }
                    }
                    _ => (),
                }
            }
            for key in ["nodes", "floating_nodes"] {
                if let Some(children) = node[key].as_array() {
                    for child in children {
                        visit(child, output, visible, states);
                    }
                }
            }
        }
        visit(tree, None, visible, &mut state.outputs);
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, Theme};
    #[test]
    fn monitor_scale_replaces_the_theme_scale_only_on_that_output() {
        let config: Config = toml::from_str(
            "[theme]\nscale=1.25\n[overlay]\noutput='DP-1'\n[overlay.monitors.DP-1]\nscale=0.75",
        )
        .unwrap();
        let mut snapshot = Snapshot::default();
        let resolve = |snapshot: &Snapshot| config.overlay.resolve(snapshot, &config.theme).scale;
        assert_eq!(resolve(&snapshot), 1.25);
        snapshot.outputs.insert("DP-1".into(), Some(false));
        assert_eq!(resolve(&snapshot), 0.75);
    }
    #[test]
    fn fixed_output_and_per_output_settings_override_the_active_monitor() {
        let config: Config = toml::from_str("[overlay]\noutput='DP-1'\nfollow_active_output=true\n[overlay.monitors.DP-1]\nwidth=800\nfont_size=14\nhide_on_fullscreen=true").unwrap();
        let snapshot = Snapshot {
            focused_output: Some("DP-2".into()),
            outputs: [("DP-1".into(), Some(true)), ("DP-2".into(), Some(false))].into(),
        };
        let resolved = config.overlay.resolve(&snapshot, &Theme::default());
        assert_eq!(resolved.output.as_deref(), Some("DP-1"));
        assert_eq!(
            (resolved.width, resolved.font_size, resolved.hidden),
            (800., 14., true)
        );
    }
    #[test]
    fn active_monitor_selection_can_be_frozen_for_the_request() {
        let config: Config = toml::from_str("[overlay]\nfollow_active_output=true").unwrap();
        let snapshot = Snapshot {
            focused_output: Some("DP-2".into()),
            outputs: [("DP-2".into(), Some(false))].into(),
        };
        assert_eq!(
            config
                .overlay
                .resolve(&snapshot, &Theme::default())
                .output
                .as_deref(),
            Some("DP-2")
        );
        let mut frozen = config.overlay.clone();
        frozen.output = Some("DP-2".into());
        let moved = Snapshot {
            focused_output: Some("DP-3".into()),
            outputs: [("DP-2".into(), Some(false)), ("DP-3".into(), Some(false))].into(),
        };
        assert_eq!(
            frozen.resolve(&moved, &Theme::default()).output.as_deref(),
            Some("DP-2")
        );
    }
    #[test]
    fn unknown_fullscreen_state_keeps_opted_in_requests_hidden() {
        let config: Config = toml::from_str("[overlay]\nhide_on_fullscreen=true").unwrap();
        assert!(
            config
                .overlay
                .resolve(&Snapshot::default(), &Theme::default())
                .hidden
        );
        let snapshot = Snapshot {
            focused_output: Some("DP-1".into()),
            outputs: [("DP-1".into(), Some(false))].into(),
        };
        assert!(!config.overlay.resolve(&snapshot, &Theme::default()).hidden);
        assert!(
            !Overlay::default()
                .resolve(&Snapshot::default(), &Theme::default())
                .hidden
        );
    }
    #[test]
    fn sway_checks_only_visible_workspaces_and_handles_global_fullscreen() {
        let outputs = serde_json::json!([{"name":"DP-1","active":true,"focused":true},{"name":"DP-2","active":true}]);
        let workspaces =
            serde_json::json!([{"name":"1","visible":true},{"name":"2","visible":false}]);
        let tree = serde_json::json!({"nodes":[{"type":"output","name":"DP-1","nodes":[{"type":"workspace","name":"2","nodes":[{"type":"con","fullscreen_mode":1}]},{"type":"workspace","name":"1","floating_nodes":[{"type":"floating_con","fullscreen_mode":1}]}]}]});
        let snapshot = Snapshot::from_sway_values(&outputs, &workspaces, &tree).unwrap();
        assert_eq!(snapshot.focused_output.as_deref(), Some("DP-1"));
        assert_eq!(snapshot.outputs["DP-1"], Some(true));
        assert_eq!(snapshot.outputs["DP-2"], Some(false));
        let hidden = serde_json::json!({"nodes":[{"type":"output","name":"DP-1","nodes":[{"type":"workspace","name":"1","fullscreen_mode":1,"nodes":[{"type":"con","fullscreen_mode":0}]},{"type":"workspace","name":"2","nodes":[{"type":"con","fullscreen_mode":1}]}]}]});
        assert_eq!(
            Snapshot::from_sway_values(&outputs, &workspaces, &hidden)
                .unwrap()
                .outputs["DP-1"],
            Some(false)
        );
        let global = serde_json::json!({"nodes":[{"type":"con","fullscreen_mode":2}]});
        assert!(
            Snapshot::from_sway_values(&outputs, &workspaces, &global)
                .unwrap()
                .outputs
                .values()
                .all(|v| *v == Some(true))
        );
    }
    #[test]
    fn niri_socket_reads_output_selection_and_preserves_unknown_fullscreen() {
        use std::os::unix::net::UnixListener;
        let path =
            std::env::temp_dir().join(format!("keyveil-monitor-{}.sock", std::process::id()));
        let listener = UnixListener::bind(&path).unwrap();
        let thread = std::thread::spawn(move || {
            for (expected, reply) in [
                (
                    "Outputs",
                    serde_json::json!({"DP-1":{"logical":{}},"DP-2":{"logical":null}}),
                ),
                ("FocusedOutput", serde_json::json!({"name":"DP-1"})),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(stream.try_clone().unwrap())
                    .read_line(&mut line)
                    .unwrap();
                assert_eq!(serde_json::from_str::<String>(&line).unwrap(), expected);
                serde_json::to_writer(&mut stream, &serde_json::json!({"Ok":{expected:reply}}))
                    .unwrap();
                stream.write_all(b"\n").unwrap();
            }
        });
        let snapshot = Snapshot::from_niri_socket(&path).unwrap();
        assert_eq!(snapshot.focused_output.as_deref(), Some("DP-1"));
        assert_eq!(snapshot.outputs, [("DP-1".into(), None)].into());
        thread.join().unwrap();
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn sway_socket_uses_read_only_requests_and_parses_framed_replies() {
        use std::os::unix::net::UnixListener;
        let path =
            std::env::temp_dir().join(format!("keyveil-sway-monitor-{}.sock", std::process::id()));
        let listener = UnixListener::bind(&path).unwrap();
        let thread = std::thread::spawn(move || {
            for (kind, reply) in [
                (
                    3u32,
                    serde_json::json!([{"name":"DP-1","active":true,"focused":true}]),
                ),
                (1, serde_json::json!([])),
                (4, serde_json::json!({"nodes":[]})),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut header = [0; 14];
                stream.read_exact(&mut header).unwrap();
                assert_eq!(&header[..6], b"i3-ipc");
                assert_eq!(u32::from_ne_bytes(header[6..10].try_into().unwrap()), 0);
                assert_eq!(u32::from_ne_bytes(header[10..].try_into().unwrap()), kind);
                let bytes = serde_json::to_vec(&reply).unwrap();
                stream.write_all(b"i3-ipc").unwrap();
                stream
                    .write_all(&(bytes.len() as u32).to_ne_bytes())
                    .unwrap();
                stream.write_all(&kind.to_ne_bytes()).unwrap();
                stream.write_all(&bytes).unwrap();
            }
        });
        let snapshot = Snapshot::from_sway_socket(&path).unwrap();
        assert_eq!(snapshot.focused_output.as_deref(), Some("DP-1"));
        assert_eq!(snapshot.outputs["DP-1"], Some(false));
        thread.join().unwrap();
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    #[ignore = "reads the current compositor socket"]
    fn current_compositor_snapshot() {
        let snapshot = Snapshot::current().unwrap();
        assert!(!snapshot.outputs.is_empty());
        assert!(
            snapshot
                .focused_output
                .as_ref()
                .is_some_and(|o| snapshot.outputs.contains_key(o))
        );
        assert!(
            snapshot.outputs.values().any(Option::is_some),
            "fullscreen state unavailable on every output"
        );
        println!(
            "connected_outputs={} fullscreen_known_outputs={} focused_output_known=true",
            snapshot.outputs.len(),
            snapshot.outputs.values().filter(|v| v.is_some()).count()
        );
    }
}
