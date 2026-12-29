//! System service definitions for the native Linux binaries in an AppImage.
use crate::{Config, config::Display};
use std::collections::BTreeMap;

const SANDBOX: &str = "LimitCORE=0
UMask=0077
NoNewPrivileges=yes
ProtectSystem=strict
";

const UNPRIVILEGED: &str = "ProtectHome=read-only
CapabilityBoundingSet=
AmbientCapabilities=
";

const FONTS: &str = "Environment=KEYVEIL_FONT=/opt/keyveil/share/fonts/IBMPlexSansJP-Regular.ttf
Environment=KEYVEIL_CODE_FONT=/opt/keyveil/share/fonts/OpenMono-Regular.ttf
";

#[derive(Default)]
pub struct Units {
    pub files: BTreeMap<String, String>,
    pub accounts: BTreeMap<String, Account>,
    users: String,
    directories: String,
}

pub enum Account {
    Group,
    User,
    KeyStore { desktop_uid: u32 },
}

enum Broker {
    AiSudo,
    Sudo,
    OpenPgp,
    Ssh,
    Git,
}

impl Units {
    fn socket(&mut self, name: &str, settings: &str) {
        self.files.insert(
            format!("/etc/systemd/system/keyveil-{name}.socket"),
            format!("[Unit]\nAfter=systemd-tmpfiles-setup.service\n\n[Socket]\n{settings}RemoveOnStop=yes\n\n[Install]\nWantedBy=sockets.target\n"),
        );
    }

    fn service(&mut self, name: &str, dependencies: &str, settings: &str) {
        let mut unit = format!("[Unit]\nDescription=Keyveil {name}\n");
        if name.ends_with('@') {
            unit.push_str("CollectMode=inactive-or-failed\n");
        }
        if !dependencies.is_empty() {
            unit.push_str(&format!("Requires={dependencies}\nAfter={dependencies}\n"));
        }
        unit.push_str(&format!("\n[Service]\n{SANDBOX}"));
        if !matches!(name, "sudo-source@" | "ai-sudo-source@") {
            unit.push_str(UNPRIVILEGED);
        }
        unit.push_str(settings);
        self.files
            .insert(format!("/etc/systemd/system/keyveil-{name}.service"), unit);
    }

    fn connector(&mut self, name: &str, uid: u32) -> String {
        let connector = format!("{name}-display");
        let path = format!("/run/keyveil-{connector}.sock");
        self.socket(
            &connector,
            &format!(
                "ListenStream={path}
SocketUser=keyveil-{name}
SocketMode=0600
Accept=yes
MaxConnections=16
"
            ),
        );
        self.service(
            &format!("{connector}@"),
            "",
            &format!(
                "User={uid}
ExecStart=/opt/keyveil/bin/keyveil-display-connect {uid}
StandardInput=socket
StandardOutput=null
StandardError=null
RuntimeMaxSec=3
InaccessiblePaths=-/home -/root
ProcSubset=pid
PrivateDevices=yes
RestrictAddressFamilies=AF_UNIX
RestrictNamespaces=yes
SystemCallFilter=@system-service
SystemCallFilter=~ptrace process_vm_readv process_vm_writev pidfd_getfd
"
            ),
        );
        path
    }

    fn display(&mut self, config: &Config, broker: Broker) {
        use Broker::*;
        let (name, mode, max, dependency) = match broker {
            AiSudo => ("sudo", "sudo-broker", 1, "keyveil-ai-sudo-source.socket"),
            Sudo => ("sudo-input", "sudo", 1, "keyveil-sudo-source.socket"),
            OpenPgp => ("gpg", "gpg", 1, "keyveil-gpg-agent.service"),
            Ssh => ("ssh", "ssh", 16, "keyveil-ssh-agent.service"),
            Git => ("git", "git", 4, ""),
        };
        let uid = config.uid;
        let role = format!("keyveil-{name}");
        let mut requires = Vec::new();
        if !matches!(broker, AiSudo) {
            requires.push("keyveil-credential-lease.socket".to_string());
        }
        if !dependency.is_empty() {
            requires.push(dependency.to_string());
        }
        let display = match &config.display {
            Display::System {
                compositor_unit,
                wayland_socket,
            } => {
                format!("{compositor_unit} {wayland_socket}")
            }
            Display::User { user_compositor } => {
                let endpoint = self.connector(name, uid);
                requires.push(format!("{role}-display.socket"));
                format!("{} {endpoint}", user_compositor.placement.selector())
            }
        };
        let requires = requires.join(" ");
        let (home, account) = match broker {
            OpenPgp | Ssh => (
                format!("/var/lib/{role}"),
                Account::KeyStore { desktop_uid: uid },
            ),
            _ => ("-".to_string(), Account::User),
        };
        self.accounts.insert(role.clone(), account);
        self.users.push_str(&format!("u {role} - - {home}\n"));
        self.socket(
            name,
            &format!(
                "ListenStream=/run/{role}-{uid}.sock
SocketUser={uid}
SocketMode=0600
Accept=yes
MaxConnections={max}
"
            ),
        );
        let mut settings = format!(
            "User={role}
Group={role}
Environment=XDG_RUNTIME_DIR=/run/{role}
{FONTS}StandardInput=socket
StandardOutput=null
PrivateDevices=yes
"
        );
        if matches!(broker, AiSudo) {
            settings.push_str(&format!(
                "ExecStart=/opt/keyveil/bin/keyveil sudo-broker {uid} {display}
StandardError=journal
RestrictAddressFamilies=AF_UNIX
RuntimeDirectory=keyveil-sudo
RuntimeDirectoryMode=0700
RuntimeMaxSec=130
"
            ));
            self.service("sudo@", &requires, &settings);
            return;
        }
        self.users
            .push_str(&format!("m {role} keyveil-input-clients\n"));
        self.directory(&format!("/run/{role}"), &role);
        let families = match broker {
            Ssh | Git => "AF_UNIX AF_INET AF_INET6 AF_NETLINK",
            _ => "AF_UNIX",
        };
        let timeout = if matches!(broker, Ssh) {
            "infinity"
        } else {
            "130"
        };
        settings.push_str(&format!(
            "ExecStart=/opt/keyveil/bin/keyveil-credential-broker {mode} {uid} {display}
StandardError=null
RestrictAddressFamilies={families}
ReadWritePaths=/run/{role}
RuntimeMaxSec={timeout}
"
        ));
        if matches!(broker, OpenPgp) {
            settings.push_str("ReadWritePaths=/var/lib/keyveil-gpg\n");
        }
        if matches!(broker, Git) {
            settings.push_str("RuntimeDirectory=keyveil-git/%i\nRuntimeDirectoryMode=0700\n");
        }
        self.service(&format!("{name}@"), &requires, &settings);
    }

    fn directory(&mut self, path: &str, role: &str) {
        self.directories
            .push_str(&format!("d {path} 0700 {role} {role} -\n"));
    }

    fn lease(&mut self, uid: u32, proxy: &str) {
        self.accounts
            .insert("keyveil-input-clients".into(), Account::Group);
        self.users.push_str("g keyveil-input-clients -\n");
        self.socket(
            "credential-lease",
            "ListenStream=/run/keyveil-credential-lease.sock
SocketGroup=keyveil-input-clients
SocketMode=0660
",
        );
        self.service(
            "credential-lease",
            "",
            &format!(
                "User={uid}
ExecStart={proxy} /run/user/{uid}/keyveil/daemon.sock
PrivateDevices=yes
RestrictAddressFamilies=AF_UNIX
"
            ),
        );
    }

    fn sudo_source(&mut self, uid: u32, ai: bool) {
        let (name, owner, argument) = if ai {
            ("ai-sudo-source", "keyveil-sudo", " ai")
        } else {
            ("sudo-source", "keyveil-sudo-input", "")
        };
        self.socket(
            name,
            &format!(
                "ListenStream=/run/keyveil-{name}.sock
SocketUser={owner}
SocketMode=0600
Accept=yes
MaxConnections=4
"
            ),
        );
        self.service(
            &format!("{name}@"),
            "",
            &format!(
                "DynamicUser=yes
User=keyveil-{name}
ExecStart=/opt/keyveil/bin/keyveil-sudo-source {uid} /usr/bin/sudo{argument}
StandardInput=socket
StandardOutput=null
StandardError=null
PrivateDevices=yes
RestrictAddressFamilies=AF_UNIX
ProtectHome=yes
ProcSubset=pid
RuntimeMaxSec=3
CapabilityBoundingSet=CAP_SYS_PTRACE CAP_DAC_READ_SEARCH
AmbientCapabilities=CAP_SYS_PTRACE CAP_DAC_READ_SEARCH
SystemCallFilter=@system-service
SystemCallFilter=~ptrace process_vm_readv process_vm_writev pidfd_getfd
"
            ),
        );
    }

    fn gpg_agent(&mut self) {
        self.directory("/var/lib/keyveil-gpg", "keyveil-gpg");
        self.files.insert(
            "/etc/keyveil/gpg-agent.conf".into(),
            "pinentry-program /opt/keyveil/bin/keyveil-pinentry
no-allow-loopback-pinentry
no-allow-external-cache
"
            .into(),
        );
        self.socket(
            "gpg-agent",
            "ListenStream=/var/lib/keyveil-gpg/S.gpg-agent
SocketUser=keyveil-gpg
SocketMode=0600
FileDescriptorName=std
",
        );
        self.service("gpg-agent", "keyveil-gpg-agent.socket", "User=keyveil-gpg
Group=keyveil-gpg
ReadWritePaths=/run/keyveil-gpg /var/lib/keyveil-gpg
RestrictAddressFamilies=AF_UNIX AF_NETLINK
ExecStart=/usr/bin/gpg-agent --homedir /var/lib/keyveil-gpg --options /etc/keyveil/gpg-agent.conf --supervised
");
    }

    fn ssh_agent(&mut self) {
        self.directory("/var/lib/keyveil-ssh", "keyveil-ssh");
        self.directory("/var/lib/keyveil-ssh/keys", "keyveil-ssh");
        self.service(
            "ssh-agent",
            "",
            "User=keyveil-ssh
Group=keyveil-ssh
ReadWritePaths=/run/keyveil-ssh
RestrictAddressFamilies=AF_UNIX
ExecStartPre=/usr/bin/rm -f /run/keyveil-ssh/agent.sock
ExecStart=/usr/bin/ssh-agent -D -a /run/keyveil-ssh/agent.sock
StandardOutput=null
StandardError=null
",
        );
    }
}

pub fn generate(config: &Config, proxy: &str) -> Units {
    let mut units = Units::default();
    if config.ai_sudo {
        units.display(config, Broker::AiSudo);
        units.sudo_source(config.uid, true);
    }
    if config.credentials() {
        units.lease(config.uid, proxy);
    }
    if config.sudo {
        units.display(config, Broker::Sudo);
        units.sudo_source(config.uid, false);
    }
    if config.openpgp {
        units.display(config, Broker::OpenPgp);
        units.gpg_agent();
    }
    if config.ssh.is_some() {
        units.display(config, Broker::Ssh);
        units.ssh_agent();
    }
    if config.git.is_some() {
        units.display(config, Broker::Git);
    }
    units.files.insert(
        "/etc/sysusers.d/keyveil.conf".into(),
        std::mem::take(&mut units.users),
    );
    units.files.insert(
        "/etc/tmpfiles.d/keyveil.conf".into(),
        std::mem::take(&mut units.directories),
    );
    units
}

#[cfg(test)]
mod tests;
