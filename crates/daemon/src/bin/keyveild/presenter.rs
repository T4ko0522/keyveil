//! Authenticate the process attached to the display connection. The terminal
//! cannot register a display or nominate a different process as its owner.
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    net::sockopt::socket_peercred,
    process::{Pid, PidfdFlags, getsid, pidfd_open},
};
use std::{
    fs::{self, File},
    io,
    os::{
        fd::OwnedFd,
        unix::{fs::MetadataExt, net::UnixStream},
    },
    path::Path,
};

const DENIED: io::ErrorKind = io::ErrorKind::PermissionDenied;

pub(super) struct Presenter {
    pid: Pid,
    process: OwnedFd,
    image: File,
    sid: i32,
    plugin: bool,
}

impl Presenter {
    pub fn capture(socket: &UnixStream) -> io::Result<Self> {
        let pid = socket_peercred(socket)?.pid;
        let process = pidfd_open(pid, PidfdFlags::empty())?;
        let exe = fs::read_link(format!("/proc/{}/exe", pid.as_raw_nonzero()))?;
        let daemon = std::env::current_exe()?;
        let sibling = match daemon.file_name().and_then(|s| s.to_str()) {
            Some(".keyveild-wrapped") => daemon.with_file_name(".keyveil-wrapped"),
            Some("keyveild") => daemon.with_file_name("keyveil"),
            _ => return Err(DENIED.into()),
        };
        let plugin = exe != sibling;
        if plugin && !installed_plugin(&exe) {
            return Err(DENIED.into());
        }
        let image = keyveil_core::executable::pin(&exe)?;
        let sid = getsid(Some(pid))?.as_raw_nonzero().get();
        let peer = Self {
            pid,
            process,
            image,
            sid,
            plugin,
        };
        peer.check()?;
        Ok(peer)
    }

    fn check(&self) -> io::Result<()> {
        let path = format!("/proc/{}", self.pid.as_raw_nonzero());
        let actual = fs::metadata(format!("{path}/exe"))?;
        let image = self.image.metadata()?;
        if (image.dev(), image.ino()) != (actual.dev(), actual.ino())
            || getsid(Some(self.pid))?.as_raw_nonzero().get() != self.sid
            || !fs::read_to_string(format!("{path}/status"))?
                .lines()
                .any(|line| {
                    line.strip_prefix("TracerPid:")
                        .is_some_and(|s| s.trim() == "0")
                })
            || !clean_loader(&fs::read(format!("{path}/environ"))?)
            || poll(
                &mut [PollFd::new(&self.process, PollFlags::IN)],
                Some(&Timespec::default()),
            )? != 0
        {
            return Err(DENIED.into());
        }
        Ok(())
    }

    pub fn authorizes(&self, launch: &keyveil_daemon::Launch, cache_allowed: bool) -> bool {
        self.pid.as_raw_nonzero().get() == launch.presenter
            && self.sid == launch.sid
            && (!launch.cache || (!self.plugin && cache_allowed))
            && self.check().is_ok()
    }
}

fn installed_plugin(path: &Path) -> bool {
    option_env!("KEYVEIL_NH_PRESENTER").is_some_and(|expected| path == Path::new(expected))
}

fn clean_loader(env: &[u8]) -> bool {
    !env.split(|&b| b == 0).any(|entry| {
        [b"LD_PRELOAD=".as_slice(), b"LD_AUDIT="].iter().any(|key| {
            entry
                .strip_prefix(*key)
                .is_some_and(|value| !value.is_empty())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_name_is_not_an_installed_plugin_identity() {
        assert!(!installed_plugin(Path::new(
            "/nix/store/00000000000000000000000000000000-keyveil-plugin-nh-0.1.0/bin/.keyveil-nh-wrapped"
        )));
        if let Some(path) = option_env!("KEYVEIL_NH_PRESENTER") {
            assert!(installed_plugin(Path::new(path)));
        }
    }

    #[test]
    fn an_explicit_loader_override_is_not_a_clean_presenter() {
        assert!(clean_loader(b"LANG=C\0LD_PRELOAD=\0"));
        assert!(!clean_loader(b"LANG=C\0LD_PRELOAD=fixture\0"));
        assert!(!clean_loader(b"LD_AUDIT=fixture\0LANG=C\0"));
    }
}
