use crate::{Config, config::Display, units};
use std::{collections::BTreeMap, io};

pub const BASE: &str = "/opt/keyveil/";
pub const RECEIPT: &str = "/opt/keyveil/services.json";
pub const SYSTEM: &str = "/etc/systemd/system/";
pub const WANTS: &str = "/etc/systemd/system/sockets.target.wants/";

pub struct Plan {
    pub text: BTreeMap<String, String>,
    pub payload: Vec<String>,
    pub accounts: BTreeMap<String, units::Account>,
}

impl Plan {
    pub fn new(config: &Config, proxy: &str) -> io::Result<Self> {
        let units = units::generate(config, proxy);
        let mut text = units.files;
        let mut bins = Vec::new();
        if let Display::User { user_compositor } = &config.display {
            bins.push("keyveil-display-connect");
            let profile = serde_json::json!({
                "executable": user_compositor.executable,
                "placement": user_compositor.placement,
                "trust": "root-managed",
            });
            text.insert("/etc/keyveil/compositor.json".into(), profile.to_string());
        }
        if config.ai_sudo {
            bins.extend(["keyveil", "keyveild", "keyveil-ai-askpass"]);
        }
        if config.ai_sudo || config.sudo {
            bins.push("keyveil-sudo-source");
        }
        if config.credentials() {
            bins.push("keyveil-credential-broker");
        }
        if config.sudo {
            bins.push("keyveil-sudo-askpass");
        }
        if config.openpgp {
            bins.push("keyveil-pinentry");
        }
        if let Some(ssh) = &config.ssh {
            bins.push("keyveil-ssh-askpass");
            text.insert("/etc/keyveil/ssh.json".into(), serde_json::to_string(ssh)?);
        }
        if let Some(git) = &config.git {
            bins.extend(["keyveil-git-askpass", "keyveil-git-publish"]);
            text.insert("/etc/keyveil/git.json".into(), serde_json::to_string(git)?);
        }
        let mut payload: Vec<_> = bins
            .into_iter()
            .map(|name| format!("{BASE}bin/{name}"))
            .collect();
        for font in ["IBMPlexSansJP-Regular.ttf", "OpenMono-Regular.ttf"] {
            payload.push(format!("{BASE}share/fonts/{font}"));
        }
        Ok(Self {
            text,
            payload,
            accounts: units.accounts,
        })
    }

    pub fn units(&self) -> impl Iterator<Item = &str> {
        self.text
            .keys()
            .filter_map(|path| path.strip_prefix(SYSTEM))
    }

    pub fn sockets(&self) -> impl Iterator<Item = &str> {
        self.units().filter(|name| name.ends_with(".socket"))
    }

    pub fn files(&self) -> impl Iterator<Item = &String> {
        self.payload.iter().chain(self.text.keys())
    }

    pub fn print(&self) {
        for path in self.files() {
            println!("{path}");
        }
        println!("{RECEIPT}");
        for role in self.accounts.keys() {
            println!("/var/lib/keyveil-services/{role}");
        }
        for socket in self.sockets() {
            println!("{WANTS}{socket}");
        }
        println!(
            "\n/etc/sysusers.d/keyveil.conf\n{}\n/etc/tmpfiles.d/keyveil.conf\n{}",
            self.text["/etc/sysusers.d/keyveil.conf"], self.text["/etc/tmpfiles.d/keyveil.conf"]
        );
    }
}
