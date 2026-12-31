#![cfg_attr(not(test), forbid(unsafe_code))]

pub mod executable;
pub mod host;
pub mod monitors;
pub mod usb;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sudo_auth_mode_accepts_only_the_four_display_modes() {
        let parse =
            |value: &str| toml::from_str::<Config>(&format!("[agent_sudo]\nauth_mode={value}"));
        assert_eq!(
            toml::from_str::<Config>("").unwrap().agent_sudo.auth_mode,
            None
        );
        for (value, mode) in [
            ("'password'", SudoAuthMode::Password),
            ("'yubikey'", SudoAuthMode::Yubikey),
            ("'either'", SudoAuthMode::Either),
            ("'both'", SudoAuthMode::Both),
        ] {
            assert_eq!(parse(value).unwrap().agent_sudo.auth_mode, Some(mode));
        }
        for invalid in ["'other'", "true", "[]"] {
            assert!(parse(invalid).is_err());
        }
    }
    #[test]
    fn overlay_output_is_optional() {
        assert!(
            toml::from_str::<Config>("")
                .unwrap()
                .overlay
                .output
                .is_none()
        );
        let config: Config = toml::from_str("[overlay]\noutput = 'DP-1'").unwrap();
        assert_eq!(config.overlay.output.as_deref(), Some("DP-1"));
        assert!(toml::from_str::<Config>("[overlay]\nmonitor = 'DP-1'").is_err());
    }
    #[test]
    fn notification_delays_must_be_positive() {
        assert!(
            toml::from_str::<Config>(
                "[notifications]\nwaiting_after_seconds=15\nkey_left_after_seconds=120"
            )
            .is_ok()
        );
        assert!(toml::from_str::<Config>("[notifications]\nwaiting_after_seconds=0").is_err());
    }
    #[test]
    fn defaults_are_private() {
        let c: Config = toml::from_str("").unwrap();
        assert!(
            !c.agent_sudo.mcp
                && !c.agent_sudo.codex_tool_model
                && !c.agent_sudo.use_auth_cache
                && c.audit.enabled
                && !c.audit.include_arguments
                && !c.audit.include_impact
                && !c.audit.include_cwd
        );
        assert_eq!(
            (c.audit.retention_days, c.audit.max_size_mb, c.logging.level),
            (30, 50, Level::Info)
        );
        assert!(toml::from_str::<Config>("[logging]\nlevel='all'").is_err());
        assert!(toml::from_str::<Config>("[agent_sudo]\ncache=true").is_err());
        assert!(toml::from_str::<Config>("[agent_sudo]\ncodex_tool_model='true'").is_err());
    }
}

use serde::Deserialize;
use std::{env, io, path::PathBuf};

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub plugins: Plugins,
    pub overlay: Overlay,
    pub touch: Touch,
    pub notifications: Notifications,
    pub theme: Theme,
    pub logging: Logging,
    pub audit: Audit,
    pub agent_sudo: AgentSudo,
}
#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Overlay {
    pub output: Option<String>,
    pub follow_active_output: bool,
    pub hide_on_fullscreen: bool,
    pub monitors: std::collections::BTreeMap<String, monitors::MonitorSettings>,
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AgentSudo {
    pub use_auth_cache: bool,
    pub mcp: bool,
    pub codex_tool_model: bool,
    pub auth_mode: Option<SudoAuthMode>,
}
/// Presentation and AskPass input preference. Only sudo/PAM decides authentication.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SudoAuthMode {
    Password,
    Yubikey,
    Either,
    Both,
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Logging {
    pub level: Level,
}
#[derive(Default, Deserialize, Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Off,
    Error,
    Warn,
    #[default]
    Info,
    Debug,
    Trace,
}
#[derive(Deserialize, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Audit {
    pub enabled: bool,
    pub retention_days: u32,
    pub max_size_mb: u32,
    pub include_arguments: bool,
    pub include_cwd: bool,
    pub include_impact: bool,
}
impl Default for Audit {
    fn default() -> Self {
        Self {
            enabled: true,
            retention_days: 30,
            max_size_mb: 50,
            include_arguments: false,
            include_cwd: false,
            include_impact: false,
        }
    }
}

pub fn xdg_dir(var: &str, fallback: &str) -> io::Result<PathBuf> {
    env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(fallback))
        })
        .map(|p| p.join("keyveil"))
        .ok_or(io::ErrorKind::NotFound.into())
}
impl Config {
    pub fn load() -> io::Result<Self> {
        let path = xdg_dir("XDG_CONFIG_HOME", ".config")?.join("config.toml");
        match host::open_regular(path) {
            Ok(file) => {
                let data = io::read_to_string(file)?;
                let config: Self = toml::from_str(&data).map_err(|_| io::ErrorKind::InvalidData)?;
                let theme = &config.theme;
                if config.overlay.monitors.values().any(|m| !m.valid())
                    || !Theme::SCALE_RANGE.contains(&theme.scale)
                    || !theme.radius.is_finite()
                    || theme.radius < 0.
                    || !(8.0..=20.0).contains(&theme.font_size)
                    || !(380.0..=1200.0).contains(&theme.width)
                    || theme
                        .foreground
                        .iter()
                        .chain(&theme.background)
                        .any(|v| !(0.0..=1.0).contains(v))
                    || config
                        .touch
                        .waiting_file
                        .as_ref()
                        .is_some_and(|p| !p.is_absolute())
                {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                Ok(config)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }
}
#[derive(Debug, Copy, Clone)]
pub enum Diagnostic {
    Granted,
    Rejected,
    Released,
    Disconnected,
    Expired,
    Locked,
    Cancelled,
}
fn diagnostic_message(level: Level, id: u64, event: Diagnostic, elapsed_ms: u64) -> Option<String> {
    let (threshold, priority) = match event {
        Diagnostic::Rejected | Diagnostic::Disconnected | Diagnostic::Expired => (Level::Warn, 4),
        _ => (Level::Info, 6),
    };
    (level>=threshold).then(||format!(
            "PRIORITY={priority}\nSYSLOG_IDENTIFIER=keyveild\nMESSAGE=request={id} event={event:?} elapsed_ms={elapsed_ms}\n"
        ))
}
/// Only for keyveild. Never send argv or caller-supplied strings.
pub fn diagnose(level: Level, id: u64, event: Diagnostic, elapsed_ms: u64) {
    if let Some(line) = diagnostic_message(level, id, event, elapsed_ms)
        && let Ok(socket) = std::os::unix::net::UnixDatagram::unbound()
    {
        let _ = socket
            .set_nonblocking(true)
            .and_then(|_| socket.send_to(line.as_bytes(), "/run/systemd/journal/socket"));
    }
}

mod outcome;
pub use outcome::Outcome;

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub scale: f32,
    pub font_size: f32,
    pub width: f32,
    pub background: [f32; 4],
    pub foreground: [f32; 4],
    pub radius: f32,
    pub animation: bool,
}
impl Theme {
    const SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.5..=2.;
    pub const DEFAULT_WIDTH: f32 = 604.;
}
impl Default for Theme {
    fn default() -> Self {
        Self {
            scale: 1.,
            font_size: 11.,
            width: Self::DEFAULT_WIDTH,
            background: [0., 0., 0., 1.],
            foreground: [0.93, 0.95, 0.98, 1.],
            radius: 32.,
            animation: true,
        }
    }
}
pub fn japanese() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|name| env::var(name).ok())
        .find(|v| !v.is_empty())
        .is_some_and(|v| v.split(['_', '.', '-', '@']).next() == Some("ja"))
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Touch {
    pub waiting_file: Option<PathBuf>,
    pub openpgp_detector: bool,
}

#[cfg(test)]
mod journal_tests {
    use super::*;
    #[test]
    fn trace_uses_only_public_fields() {
        let (sender, receiver) = std::os::unix::net::UnixDatagram::pair().unwrap();
        receiver.set_nonblocking(true).unwrap();
        let mut buf = [0; 256];
        for level in [
            Level::Off,
            Level::Error,
            Level::Warn,
            Level::Info,
            Level::Debug,
            Level::Trace,
        ] {
            if let Some(data) = diagnostic_message(level, 42, Diagnostic::Granted, 17) {
                sender.send(data.as_bytes()).unwrap();
            }
            if level < Level::Info {
                assert_eq!(
                    receiver.recv(&mut buf).unwrap_err().kind(),
                    io::ErrorKind::WouldBlock
                );
            } else {
                let len = receiver.recv(&mut buf).unwrap();
                assert_eq!(&buf[..len],b"PRIORITY=6\nSYSLOG_IDENTIFIER=keyveild\nMESSAGE=request=42 event=Granted elapsed_ms=17\n");
            }
        }
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;

    #[test]
    fn theme_dimensions_load_defaults_and_configured_values() {
        let defaults = Theme::default();
        assert_eq!(defaults.scale, 1.);
        assert_eq!(defaults.font_size, 11.);
        assert_eq!(defaults.width, Theme::DEFAULT_WIDTH);
        let config: Config = toml::from_str("[theme]\nfont_size=14.0\nwidth=800.0").unwrap();
        assert_eq!(config.theme.font_size, 14.);
        assert_eq!(config.theme.width, 800.);
    }
}

#[derive(Debug, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Notifications {
    pub desktop: bool,
    pub sound: bool,
    pub speech: bool,
    pub waiting_after_seconds: Option<std::num::NonZeroU32>,
    pub key_left_after_seconds: Option<std::num::NonZeroU32>,
}

#[cfg(test)]
mod notification_output_tests {
    use super::*;
    #[test]
    fn notification_outputs_are_independently_configurable() {
        let defaults = Config::default().notifications;
        assert!(defaults.desktop);
        assert!(!defaults.sound);
        assert!(!defaults.speech);
        let config: Config =
            toml::from_str("[notifications]\ndesktop=false\nsound=true\nspeech=true").unwrap();
        assert!(!config.notifications.desktop);
        assert!(config.notifications.sound);
        assert!(config.notifications.speech);
    }
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            desktop: true,
            sound: false,
            speech: false,
            waiting_after_seconds: None,
            key_left_after_seconds: None,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Plugins {
    pub ssh: Plugin,
    pub nh: Plugin,
    pub age: Plugin,
    pub pkcs11: Plugin,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Plugin {
    pub enable: bool,
}
