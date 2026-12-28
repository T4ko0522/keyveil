use keyveil_credentials::managed::{git, ssh};
use serde::{Deserialize, Serialize};
use std::io::{self, Read};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub uid: u32,
    pub compositor_unit: String,
    pub wayland_socket: String,
    #[serde(default)]
    pub ai_sudo: bool,
    #[serde(default)]
    pub sudo: bool,
    #[serde(default)]
    pub openpgp: bool,
    pub ssh: Option<ssh::Policy>,
    pub git: Option<git::Policy>,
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
        // These two fields become literal arguments in systemd ExecStart.
        let unit = &self.compositor_unit;
        if unit.len() > 255
            || !unit
                .strip_suffix(".service")
                .is_some_and(|name| literal(name, b"_.@:-") && !name.ends_with('@'))
        {
            return Err(invalid("invalid compositor_unit"));
        }
        if self.wayland_socket.len() > 107 || !absolute(&self.wayland_socket) {
            return Err(invalid("invalid wayland_socket"));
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
