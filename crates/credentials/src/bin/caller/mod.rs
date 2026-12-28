//! Authenticate standard credential adapters before showing a secret input.
mod pipe;
use pipe::{has_pipe, same_file};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    process::{PidfdFlags, getppid, pidfd_open},
};
use std::{
    fs::{self, File, Metadata},
    io,
    os::{fd::OwnedFd, unix::fs::FileTypeExt},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
#[allow(dead_code)] // This module is shared by distinct adapter executables.
pub enum Source {
    Git,
    Ssh,
    Pinentry,
}

fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

impl Source {
    fn programs(self) -> Vec<PathBuf> {
        match self {
            Self::Git => {
                let mut git = vec![keyveil_core::host::Program::Git.path().to_path_buf()];
                if let Some(full) = option_env!("KEYVEIL_FULL_GIT_PROGRAM") {
                    git.push(full.into());
                }
                let helpers = git
                    .iter()
                    .filter_map(|program| {
                        let _installed = keyveil_core::executable::pin(program).ok()?;
                        // Ask only the installed Git, without caller-supplied
                        // GIT_EXEC_PATH, PATH, or loader environment.
                        let output = std::process::Command::new(program)
                            .env_clear()
                            .arg("--exec-path")
                            .output()
                            .ok()?;
                        if !output.status.success() {
                            return None;
                        }
                        let directory = String::from_utf8(output.stdout).ok()?;
                        let directory = Path::new(directory.trim_end_matches('\n'));
                        directory.is_absolute().then(|| {
                            [
                                directory.join("git-remote-http"),
                                directory.join("git-remote-https"),
                            ]
                        })
                    })
                    .flatten()
                    .collect::<Vec<_>>();
                git.extend(helpers);
                git
            }
            Self::Ssh => vec![
                PathBuf::from(option_env!("KEYVEIL_SSH_PROGRAM").unwrap_or("/usr/bin/ssh")),
                PathBuf::from(
                    option_env!("KEYVEIL_SSH_KEYGEN_PROGRAM").unwrap_or("/usr/bin/ssh-keygen"),
                ),
                PathBuf::from(option_env!("KEYVEIL_SSH_ADD_PROGRAM").unwrap_or("/usr/bin/ssh-add")),
            ],
            Self::Pinentry => vec![PathBuf::from(
                option_env!("KEYVEIL_GPG_AGENT_PROGRAM").unwrap_or("/usr/bin/gpg-agent"),
            )],
        }
    }
}

/// Holds the original process and executable for the lifetime of a request.
/// The standard external protocols do not supply a Keyveil launch capability.
/// This verifies the installed parent and its pipe without authenticating the
/// complete provenance of code running inside that parent process.
pub struct Caller {
    parent: PathBuf,
    process: OwnedFd,
    executable: File,
    response: Metadata,
    request: Option<Metadata>,
}

impl Caller {
    pub fn capture(source: Source) -> io::Result<Self> {
        let pid = getppid()
            .filter(|pid| pid.as_raw_nonzero().get() > 1)
            .ok_or_else(denied)?;
        let process = pidfd_open(pid, PidfdFlags::empty())?;
        if getppid() != Some(pid) {
            return Err(denied());
        }
        let parent = PathBuf::from(format!("/proc/{}", pid.as_raw_nonzero().get()));
        let executable = {
            let actual = fs::metadata(parent.join("exe"))?;
            source
                .programs()
                .iter()
                .find_map(|path| {
                    let file = keyveil_core::executable::pin(path).ok()?;
                    same_file(&actual, &file.metadata().ok()?).then_some(file)
                })
                .ok_or_else(denied)?
        };
        let response = fs::metadata("/proc/self/fd/1")?;
        let request = matches!(source, Source::Pinentry)
            .then(|| fs::metadata("/proc/self/fd/0"))
            .transpose()?;
        if !response.file_type().is_fifo()
            || request
                .as_ref()
                .is_some_and(|request| !request.file_type().is_fifo())
        {
            return Err(denied());
        }
        let caller = Self {
            parent,
            process,
            executable,
            response,
            request,
        };
        caller.validate()?;
        Ok(caller)
    }

    pub fn validate(&self) -> io::Result<()> {
        self.validate_metadata(&fs::metadata("/proc/self/fd/1")?)
    }

    #[allow(dead_code)] // SSH detaches stdout while keeping the response FD.
    pub fn validate_response(&self, response: &File) -> io::Result<()> {
        self.validate_metadata(&response.metadata()?)
    }

    fn validate_metadata(&self, response: &Metadata) -> io::Result<()> {
        let mut process = [PollFd::new(&self.process, PollFlags::IN)];
        if poll(
            &mut process,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            }),
        )? != 0
        {
            return Err(denied());
        }
        if !same_file(&self.response, response) {
            return Err(denied());
        }
        {
            let expected = &self.executable;
            if !same_file(
                &expected.metadata()?,
                &fs::metadata(self.parent.join("exe"))?,
            ) || !has_pipe(&self.parent, &self.response, libc::O_RDONLY)?
            {
                return Err(denied());
            }
            if let Some(request) = &self.request
                && (!same_file(request, &fs::metadata("/proc/self/fd/0")?)
                    || !has_pipe(&self.parent, request, libc::O_WRONLY)?)
            {
                return Err(denied());
            }
        }
        Ok(())
    }
}
