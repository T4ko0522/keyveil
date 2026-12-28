//! Protected credential clients. Public requests carry typed operations only.
//! The private, per-dialog connection is never passed to the desktop caller.
pub mod dialog;
pub mod git;
pub mod gpg;
pub mod ssh;
pub mod sudo;
pub mod wire;

use rustix::{net::sockopt::socket_peercred, process::geteuid};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    os::{
        fd::AsFd,
        unix::{fs::MetadataExt, net::UnixStream},
    },
    path::PathBuf,
    time::Duration,
};

pub const DENIED: io::ErrorKind = io::ErrorKind::PermissionDenied;
pub const LIMIT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Git,
    Gpg,
    Sudo,
    Ssh,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Self::Git => "keyveil-git",
            Self::Gpg => "keyveil-gpg",
            Self::Sudo => "keyveil-sudo-input",
            Self::Ssh => "keyveil-ssh",
        }
    }

    pub fn connect(self) -> io::Result<UnixStream> {
        let uid = geteuid().as_raw();
        if uid == 0 {
            return Err(DENIED.into());
        }
        let path = format!("/run/{}-{uid}.sock", self.name());
        let server = UnixStream::connect(path)?;
        let peer = socket_peercred(&server)?;
        if !peer.uid.is_root() || peer.pid.as_raw_nonzero().get() != 1 {
            return Err(DENIED.into());
        }
        server.set_read_timeout(Some(LIMIT + Duration::from_secs(5)))?;
        server.set_write_timeout(Some(Duration::from_secs(2)))?;
        Ok(server)
    }

    pub fn directory(self) -> PathBuf {
        PathBuf::from("/run").join(self.name())
    }

    pub fn private_channel(self, id: u32) -> PathBuf {
        self.directory().join(format!("operation-{id}.sock"))
    }

    pub fn socket(self) -> PathBuf {
        self.directory().join("prompt.sock")
    }

    /// Only system services are given these private, root-provisioned paths.
    pub fn require_owner(self) -> io::Result<()> {
        let run = fs::symlink_metadata("/run")?;
        let dir = fs::symlink_metadata(self.directory())?;
        if !run.is_dir()
            || run.uid() != 0
            || run.mode() & 0o022 != 0
            || !dir.is_dir()
            || dir.mode() & 0o7777 != 0o700
            || dir.uid() == 0
            || dir.uid() != geteuid().as_raw()
        {
            return Err(DENIED.into());
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Operation {
    Git(git::Operation),
    Gpg(gpg::Operation),
    Ssh(ssh::Operation),
}

impl Operation {
    fn role(&self) -> Role {
        match self {
            Self::Git(_) => Role::Git,
            Self::Gpg(_) => Role::Gpg,
            Self::Ssh(_) => Role::Ssh,
        }
    }

    /// Descriptors are exclusively the application's data input and product
    /// output. Status messages and credential replies use separate channels.
    pub fn run(
        &self,
        input: &impl AsFd,
        output: &impl AsFd,
        mut status: impl FnMut(Progress) -> io::Result<()>,
    ) -> io::Result<u8> {
        let mut server = self.role().connect()?;
        wire::send(&mut server, self)?;
        keyveil_daemon::streams::send_pair(&server, input.as_fd(), output.as_fd())?;
        loop {
            match wire::read(&mut server)? {
                Event::Exit(code) => return Ok(code),
                Event::Status(progress) => {
                    if matches!(progress, Progress::Connected) {
                        if !matches!(self, Self::Ssh(ssh::Operation::Connect { .. })) {
                            return Err(DENIED.into());
                        }
                        server.set_read_timeout(None)?;
                    }
                    status(progress)?;
                }
            }
        }
    }
}

#[derive(Serialize, Deserialize)]
pub enum Event {
    Status(Progress),
    Exit(u8),
}

#[derive(Serialize, Deserialize)]
pub enum Progress {
    Gpg(String),
    Connected,
    Touch,
}
