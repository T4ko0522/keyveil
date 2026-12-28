//! Bind an AskPass pipe to one committed local sudo invocation.
use super::DENIED;
use keyveil_daemon::streams;
use rustix::net::sockopt::socket_peercred;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    os::{
        fd::AsFd,
        linux::net::SocketAddrExt,
        unix::{
            ffi::OsStrExt,
            fs::MetadataExt,
            net::{SocketAddr, UnixStream},
        },
    },
    path::Path,
    time::Duration,
};

#[derive(Debug, PartialEq, Eq)]
pub struct Invocation([u8; 32]);

impl Invocation {
    pub fn new(cwd: &Path, arguments: &[String]) -> Self {
        let mut hash = Self::start(cwd);
        for arg in arguments {
            hash.update(arg);
            hash.update([0]);
        }
        Self(hash.finalize().into())
    }

    fn start(cwd: &Path) -> Sha256 {
        Sha256::new()
            .chain_update(cwd.as_os_str().as_bytes())
            .chain_update([0])
    }

    pub fn from_process(cwd: &Path, cmdline: &[u8]) -> io::Result<Self> {
        // The verifier checks the actual executable separately. Wrappers can
        // change argv[0]. All other bytes including empty args must match.
        let args = &cmdline[cmdline.iter().position(|b| *b == 0).ok_or(DENIED)? + 1..];
        if !args.ends_with(&[0]) {
            return Err(DENIED.into());
        }
        Ok(Self(Self::start(cwd).chain_update(args).finalize().into()))
    }

    pub fn digest(&self) -> &[u8; 32] {
        &self.0
    }
}

pub fn broker_uid() -> io::Result<u32> {
    let run = fs::symlink_metadata("/run")?;
    let directory = fs::symlink_metadata("/run/keyveil-sudo")?;
    if !run.is_dir()
        || run.uid() != 0
        || run.mode() & 0o022 != 0
        || !directory.is_dir()
        || directory.uid() == 0
        || directory.mode() & 0o7777 != 0o700
    {
        return Err(DENIED.into());
    }
    Ok(directory.uid())
}

pub fn address(uid: u32, sudo: u32) -> io::Result<SocketAddr> {
    if uid == 0 || sudo <= 1 {
        return Err(DENIED.into());
    }
    SocketAddr::from_abstract_name(format!("keyveil-ai-askpass-{uid}-{sudo}"))
}

fn source(path: &str, caller: &UnixStream, response: &File) -> io::Result<UnixStream> {
    let service = UnixStream::connect(path)?;
    let owner = socket_peercred(&service)?;
    if !owner.uid.is_root() || owner.pid.as_raw_nonzero().get() != 1 {
        return Err(DENIED.into());
    }
    let timeout = Some(Duration::from_secs(2));
    service.set_write_timeout(timeout)?;
    service.set_read_timeout(timeout)?;
    streams::send_pair(&service, caller.as_fd(), response.as_fd())?;
    Ok(service)
}

fn sudo_pid(mut service: impl Read) -> io::Result<u32> {
    let mut pid = [0; 4];
    service.read_exact(&mut pid)?;
    Ok(u32::from_be_bytes(pid))
}

pub fn verify(caller: &UnixStream, response: &File) -> io::Result<u32> {
    sudo_pid(source("/run/keyveil-sudo-source.sock", caller, response)?)
}

pub fn verify_local(
    caller: &UnixStream,
    response: &File,
    sudo: u32,
    terminal: i32,
    expected: &Invocation,
) -> io::Result<()> {
    let service = source("/run/keyveil-ai-sudo-source.sock", caller, response)?;
    verify_invocation(service, sudo, terminal, expected)
}

fn verify_invocation(
    mut service: impl Read,
    sudo: u32,
    terminal: i32,
    expected: &Invocation,
) -> io::Result<()> {
    let pid = sudo_pid(&mut service)?;
    let mut parent = [0; 4];
    let mut digest = [0; 32];
    service.read_exact(&mut parent)?;
    service.read_exact(&mut digest)?;
    if pid != sudo || i32::from_be_bytes(parent) != terminal || &digest != expected.digest() {
        return Err(DENIED.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_verifier_must_confirm_both_processes_and_the_reviewed_command() {
        let expected = Invocation::new(
            Path::new("/work"),
            &["-A".into(), "--".into(), "/bin/id".into()],
        );
        let mut reply = Vec::from(21_u32.to_be_bytes());
        reply.extend(13_i32.to_be_bytes());
        reply.extend(expected.digest());
        assert!(verify_invocation(&reply[..], 21, 13, &expected).is_ok());
        for len in 0..reply.len() {
            assert!(verify_invocation(&reply[..len], 21, 13, &expected).is_err());
        }
        for offset in [0, 4, 8] {
            let mut changed = reply.clone();
            changed[offset] ^= 1;
            assert!(verify_invocation(&changed[..], 21, 13, &expected).is_err());
        }
    }

    #[test]
    fn response_requires_the_complete_sudo_invocation() {
        let args = ["-k", "-A", "--", "/bin/echo", "a b", ""].map(str::to_owned);
        let request = Invocation::new(Path::new("/work"), &args);
        let observed =
            |cwd: &str, argv: &[u8]| Invocation::from_process(Path::new(cwd), argv).unwrap();
        let argv = b"sudo\0-k\0-A\0--\0/bin/echo\0a b\0\0";
        assert_eq!(request, observed("/work", argv));
        assert_ne!(request, observed("/other", argv));
        for other in [
            &b"sudo\0-A\0--\0/bin/echo\0a b\0\0"[..],
            b"sudo\0-k\0-A\0--\0/bin/echo\0a\0b\0\0",
            b"sudo\0-k\0-A\0--\0/bin/echo\0a b\0",
        ] {
            assert_ne!(request, observed("/work", other));
        }
        assert!(Invocation::from_process(Path::new("/work"), b"sudo").is_err());
    }
}
