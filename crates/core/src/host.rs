//! Host resources used by the CLI, daemon and overlay.
use std::{fs::File, io, os::unix::fs::OpenOptionsExt, path::Path, process::Command};

/// Recover the installed executable name, including Nix's wrapped executables.
/// This is lexical metadata for process identification, not an authenticity check.
pub fn executable_name(path: &Path) -> Option<&str> {
    let name = path.file_name()?.to_str()?;
    if path.starts_with("/nix/store")
        && !path
            .components()
            .any(|part| part == std::path::Component::ParentDir)
    {
        Some(
            name.strip_prefix('.')
                .and_then(|name| name.strip_suffix("-wrapped"))
                .unwrap_or(name),
        )
    } else {
        Some(name)
    }
}

/// Accept symlinks to regular files (including store paths), never wait on a FIFO.
pub fn open_regular(path: impl AsRef<Path>) -> io::Result<File> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(file)
}

/// Use the platform's D-Bus discovery, permitting only local Unix endpoints.
#[cfg(feature = "zbus")]
pub fn local_bus(address: zbus::Address) -> zbus::Result<zbus::Address> {
    use zbus::address::{Transport, transport::UnixSocket};
    if let Transport::Unix(unix) = address.transport() {
        match unix.path() {
            UnixSocket::File(path) if path.is_absolute() => return Ok(address),
            UnixSocket::Abstract(name) if !name.is_empty() => return Ok(address),
            _ => (),
        }
    }
    Err(zbus::Error::Address("local D-Bus socket required".into()))
}

/// Bound the entire D-Bus operation, including the connection and handshake.
#[cfg(feature = "zbus")]
pub fn bus_with_timeout<T>(
    future: impl Future<Output = zbus::Result<T>>,
    budget: std::time::Duration,
) -> zbus::Result<T> {
    zbus::block_on(async {
        let runtime = zruntime::SharedRuntime::current()?;
        runtime
            .timeout(budget, future)
            .await
            .map_err(io::Error::from)?
    })
}

/// Selected by the distributor at build time, never from runtime PATH.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    SystemdRun,
    Systemctl,
    Sudo,
    AiAskpass,
    Timeout,
    Journalctl,
    Git,
    Chmod,
    Chown,
    Chgrp,
    Rm,
}

impl Program {
    pub fn path(self) -> &'static Path {
        macro_rules! installed {
            ($variable:literal, $default:literal) => {{
                const PATH: &str = match option_env!($variable) {
                    Some(path) => path,
                    None => $default,
                };
                const {
                    assert!(!PATH.is_empty() && PATH.as_bytes()[0] == b'/');
                }
                PATH
            }};
        }
        Path::new(match self {
            Self::SystemdRun => installed!("KEYVEIL_SYSTEMD_RUN_PROGRAM", "/usr/bin/systemd-run"),
            Self::Systemctl => installed!("KEYVEIL_SYSTEMCTL_PROGRAM", "/usr/bin/systemctl"),
            Self::Sudo => installed!("KEYVEIL_SUDO_PROGRAM", "/usr/bin/sudo"),
            Self::AiAskpass => installed!(
                "KEYVEIL_AI_ASKPASS_PROGRAM",
                "/opt/keyveil/bin/keyveil-ai-askpass"
            ),
            Self::Timeout => installed!("KEYVEIL_TIMEOUT_PROGRAM", "/usr/bin/timeout"),
            Self::Journalctl => installed!("KEYVEIL_JOURNALCTL_PROGRAM", "/usr/bin/journalctl"),
            Self::Git => installed!("KEYVEIL_GIT_PROGRAM", "/usr/bin/git"),
            Self::Chmod => installed!("KEYVEIL_CHMOD_PROGRAM", "/usr/bin/chmod"),
            Self::Chown => installed!("KEYVEIL_CHOWN_PROGRAM", "/usr/bin/chown"),
            Self::Chgrp => installed!("KEYVEIL_CHGRP_PROGRAM", "/usr/bin/chgrp"),
            Self::Rm => installed!("KEYVEIL_RM_PROGRAM", "/usr/bin/rm"),
        })
    }

    pub fn command(self) -> Command {
        Command::new(self.path())
    }

    /// Limit a host operation using the distributor's timeout executable.
    pub fn bounded(self, budget: std::time::Duration) -> Command {
        assert!(!budget.is_zero());
        let mut command = Self::Timeout.command();
        command
            .arg("--signal=KILL")
            .arg(format!("{}s", budget.as_secs_f64()))
            .arg(self.path());
        command
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executable_names_unwrap_only_store_paths_without_parent_traversal() {
        for path in ["/usr/bin/codex", "/opt/tools/codex"] {
            assert_eq!(executable_name(Path::new(path)), Some("codex"));
        }
        assert_eq!(
            executable_name(Path::new("/nix/store/hash-codex/bin/.codex-wrapped")),
            Some("codex")
        );
        for path in [
            "/opt/bin/.codex-wrapped",
            "/nix/storehouse/bin/.codex-wrapped",
            "/nix/store/../../opt/.codex-wrapped",
        ] {
            assert_eq!(executable_name(Path::new(path)), Some(".codex-wrapped"));
        }
    }

    #[test]
    fn bounded_commands_keep_the_distributor_paths_and_deadline() {
        use std::{ffi::OsStr, time::Duration};
        let command = Program::Systemctl.bounded(Duration::from_millis(250));
        assert_eq!(command.get_program(), Program::Timeout.path());
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            [
                OsStr::new("--signal=KILL"),
                OsStr::new("0.25s"),
                Program::Systemctl.path().as_os_str()
            ]
        );
    }

    #[test]
    #[cfg(feature = "zbus")]
    fn bus_deadline_distinguishes_failed_calls_from_timeout() {
        use std::time::Duration;
        let budget = Duration::from_millis(20);
        let failed = bus_with_timeout(async { Err::<(), _>(zbus::Error::InvalidReply) }, budget);
        assert!(matches!(failed, Err(zbus::Error::InvalidReply)));
        let late = bus_with_timeout(std::future::pending::<zbus::Result<()>>(), budget);
        assert!(
            matches!(late, Err(zbus::Error::InputOutput(e)) if e.kind() == io::ErrorKind::TimedOut)
        );
    }

    #[test]
    #[cfg(feature = "zbus")]
    fn bus_endpoints_must_be_local_and_independent_of_the_working_directory() {
        for address in ["unix:path=/run/example/bus", "unix:abstract=fixture"] {
            assert!(local_bus(address.parse().unwrap()).is_ok());
        }
        for address in ["unix:path=relative", "tcp:host=localhost,port=1234"] {
            assert!(local_bus(address.parse().unwrap()).is_err());
        }
        // zbus can reject disabled transports at parse time.
        assert!(
            "unixexec:path=/bin/false"
                .parse()
                .and_then(local_bus)
                .is_err()
        );
    }

    #[test]
    fn commands_use_absolute_distributor_paths() {
        for program in [
            Program::SystemdRun,
            Program::Systemctl,
            Program::Sudo,
            Program::AiAskpass,
            Program::Timeout,
            Program::Journalctl,
            Program::Git,
            Program::Chmod,
            Program::Chown,
            Program::Chgrp,
            Program::Rm,
        ] {
            assert!(program.path().is_absolute());
            assert_eq!(program.command().get_program(), program.path());
        }
    }
}
