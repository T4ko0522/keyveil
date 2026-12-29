use keyveil_credentials::managed::{git, ssh};
use serde::{Deserialize, Serialize};
use std::io::{self, Read};

#[derive(Deserialize, Serialize)]
pub struct Config {
    pub uid: u32,
    #[serde(flatten)]
    pub display: Display,
    #[serde(default)]
    pub ai_sudo: bool,
    #[serde(default)]
    pub sudo: bool,
    #[serde(default)]
    pub openpgp: bool,
    pub ssh: Option<ssh::Policy>,
    pub git: Option<git::Policy>,
}

// All remaining top-level fields must describe exactly one display source.
#[derive(Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Display {
    System {
        compositor_unit: String,
        wayland_socket: String,
    },
    User {
        user_compositor: UserCompositor,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UserCompositor {
    pub executable: String,
    pub placement: Placement,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Placement {
    Session,
    UserManager,
}

impl Placement {
    pub fn selector(&self) -> &'static str {
        match self {
            Self::Session => "user/session",
            Self::UserManager => "user/user-manager",
        }
    }
}

impl Config {
    pub fn credentials(&self) -> bool {
        self.sudo || self.openpgp || self.ssh.is_some() || self.git.is_some()
    }

    pub fn read(input: impl Read) -> io::Result<Self> {
        let mut bytes = Vec::new();
        input.take(1048577).read_to_end(&mut bytes)?;
        if bytes.len() > 1048576 {
            return Err(io::Error::other("configuration exceeds 1 MiB"));
        }
        let config: Self = serde_json::from_slice(&bytes)?;
        config.validate()?;
        Ok(config)
    }
}

fn literal(s: &str, extra: &[u8]) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
}

fn absolute(path: &str) -> bool {
    path.strip_prefix('/').is_some_and(|rest| {
        rest.split('/')
            .all(|part| !matches!(part, "." | "..") && literal(part, b"._+-"))
    })
}

impl Config {
    fn validate(&self) -> io::Result<()> {
        let invalid = |message| io::Error::new(io::ErrorKind::InvalidInput, message);
        if matches!(self.uid, 0 | 65534 | 65535 | u32::MAX) {
            return Err(invalid("uid must be a non-root desktop UID"));
        }
        match &self.display {
            Display::System {
                compositor_unit,
                wayland_socket,
            } => {
                // These two fields become literal arguments in systemd ExecStart.
                if compositor_unit.len() > 255
                    || !compositor_unit
                        .strip_suffix(".service")
                        .is_some_and(|name| literal(name, b"_.@:-") && !name.ends_with('@'))
                {
                    return Err(invalid("invalid compositor_unit"));
                }
                if wayland_socket.len() > 107 || !absolute(wayland_socket) {
                    return Err(invalid("invalid wayland_socket"));
                }
            }
            Display::User { user_compositor } => {
                if !absolute(&user_compositor.executable) {
                    return Err(invalid("invalid user_compositor.executable"));
                }
            }
        }
        if !self.ai_sudo && !self.credentials() {
            return Err(invalid("select at least one service"));
        }
        if let Some(policy) = &self.ssh {
            policy
                .validate()
                .map_err(|_| invalid("invalid SSH policy"))?;
        }
        if let Some(policy) = &self.git
            && (policy.repositories.is_empty()
                || policy.repositories.iter().any(|url| !git::repository(url))
                || !absolute(&policy.ca_file))
        {
            return Err(invalid("invalid Git HTTPS repositories or ca_file"));
        }
        Ok(())
    }
}
