//! A separate system service checks only sudo's process and pipe metadata.
//! This process has no display, reads no credentials and never writes to the pipe.

#[path = "caller/pipe.rs"]
mod pipe;
use keyveil_credentials::managed::sudo::Invocation;
use keyveil_daemon::streams;
use rustix::{
    fs::{OFlags, fcntl_getfl},
    net::sockopt::socket_peercred,
};
use std::{
    env,
    fs::{self, File},
    io::{self, Write},
    os::{
        fd::{AsFd, AsRawFd},
        unix::{
            fs::{FileTypeExt, MetadataExt},
            net::UnixStream,
        },
    },
    path::Path,
    process::ExitCode,
    time::Duration,
};
const DENIED: io::ErrorKind = io::ErrorKind::PermissionDenied;
fn parent_id(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|l| l.strip_prefix("PPid:")?.trim().parse().ok())
        .filter(|id| *id > 1)
}

fn privileged(status: &str, map: &str) -> bool {
    map.split_ascii_whitespace().eq(["0", "0", "4294967295"])
        && status
            .lines()
            .find_map(|l| l.strip_prefix("Uid:")?.split_ascii_whitespace().nth(1))
            == Some("0")
}

fn is_writer(pipe: &File) -> io::Result<bool> {
    let meta = pipe.metadata()?;
    Ok(meta.file_type().is_fifo()
        && fcntl_getfl(pipe)? & OFlags::ACCMODE == OFlags::WRONLY
        && fs::read_link(format!("/proc/self/fd/{}", pipe.as_raw_fd()))?
            == Path::new(&format!("pipe:[{}]", meta.ino())))
}

fn reader_exists(path: &Path, writer: &File) -> io::Result<bool> {
    pipe::has_pipe(path, &writer.metadata()?, libc::O_RDONLY)
}

fn run() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let uid = args
        .next()
        .and_then(|s| s.to_str()?.parse::<u32>().ok())
        .filter(|id| *id > 0)
        .ok_or(DENIED)?;
    let program = args.next().ok_or(DENIED)?;
    let ai = match args.next() {
        None => false,
        Some(mode) if mode == "ai" => true,
        _ => return Err(DENIED.into()),
    };
    if args.next().is_some() || !Path::new(&program).is_absolute() {
        return Err(DENIED.into());
    }
    let mut request = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    let broker = socket_peercred(&request)?;
    let role = fs::symlink_metadata(if ai {
        "/run/keyveil-sudo"
    } else {
        "/run/keyveil-sudo-input"
    })?;
    if !role.is_dir()
        || role.uid() == 0
        || role.uid() == uid
        || broker.uid.as_raw() != role.uid()
        || role.mode() & 0o7777 != 0o700
    {
        return Err(DENIED.into());
    }
    request.set_read_timeout(Some(Duration::from_secs(1)))?;
    let (origin, response) = streams::receive_fds(&request)?;
    let caller = socket_peercred(origin)?;
    let response = File::from(response);
    let pipe = response.metadata()?;
    if caller.uid.as_raw() != uid
        || !is_writer(&response)?
        || pipe.uid() != 0
        || pipe.mode() & 0o077 != 0
    {
        return Err(DENIED.into());
    }

    let child = format!("/proc/{}/status", caller.pid.as_raw_nonzero());
    let parent = parent_id(&fs::read_to_string(&child)?).ok_or(DENIED)?;
    let proc = Path::new("/proc").join(parent.to_string());
    let status = fs::read_to_string(proc.join("status"))?;
    let expected = fs::metadata(program)?;
    if !expected.is_file()
        || expected.uid() != 0
        || expected.mode() & 0o022 != 0
        || !privileged(&status, &fs::read_to_string(proc.join("uid_map"))?)
        || !pipe::same_file(&expected, &fs::metadata(proc.join("exe"))?)
        || !reader_exists(&proc, &response)?
        || parent_id(&fs::read_to_string(&child)?) != Some(parent)
    {
        return Err(DENIED.into());
    }
    request.write_all(&parent.to_be_bytes())?;
    if ai {
        let terminal = parent_id(&status).ok_or(DENIED)?;
        let invocation = Invocation::from_process(
            &fs::read_link(proc.join("cwd"))?,
            &fs::read(proc.join("cmdline"))?,
        )?;
        request.write_all(&terminal.to_be_bytes())?;
        request.write_all(invocation.digest())?;
    }
    Ok(())
}
fn main() -> ExitCode {
    if run().is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::OwnedFd;
    #[test]
    fn only_initial_root_and_a_live_parent_are_candidates() {
        assert_eq!(parent_id("PPid:\t42\n"), Some(42));
        for line in ["", "PPid:\t1\n", "PPid:\t-2\n"] {
            assert!(parent_id(line).is_none());
        }
        assert!(privileged("Uid:\t1100 0 0 0\n", "0 0 4294967295"));
        for (uids, map) in [
            ("0 1100 0 0", "0 0 4294967295"),
            ("0 0 0 0", "0 1100 1"),
            ("0 0 0 0", ""),
            ("1100 1100 1100 1100", "0 0 4294967295"),
        ] {
            assert!(!privileged(&format!("Uid:\t{uids}\n"), map));
        }
    }

    #[test]
    fn require_the_reader_of_the_same_anonymous_pipe() {
        let (reader, writer) = io::pipe().unwrap();
        let (other, _) = io::pipe().unwrap();
        let pipe = File::from(OwnedFd::from(writer));
        assert!(is_writer(&pipe).unwrap());
        let path = Path::new("/proc/self");
        assert!(reader_exists(path, &pipe).unwrap());
        assert!(!is_writer(&File::from(OwnedFd::from(other))).unwrap());
        drop(reader);
        assert!(!reader_exists(path, &pipe).unwrap());
    }
}
