//! Decode the broker arguments before opening either kind of socket.
use super::{DisplaySession, user::Placement};
use std::{io, os::unix::net::UnixStream, path::PathBuf};

/// A system service owns a Wayland socket. A user compositor is reached
/// through a private connector that supplies a separate Wayland descriptor.
pub struct DisplayTarget {
    source: Source,
    endpoint: PathBuf,
}

enum Source {
    SystemService(String),
    UserCompositor(Placement),
}

impl DisplayTarget {
    pub fn parse(selector: &str, endpoint: &str) -> io::Result<Self> {
        let source = Source::parse(selector)?;
        let endpoint = PathBuf::from(endpoint);
        if !endpoint.is_absolute()
            || endpoint.file_name().is_none()
            || endpoint
                .components()
                .any(|p| p == std::path::Component::ParentDir)
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self { source, endpoint })
    }

    pub fn connect(&self, uid: u32) -> io::Result<(UnixStream, DisplaySession)> {
        self.source
            .attach(UnixStream::connect(&self.endpoint)?, uid)
    }

    /// Only the selected policy and a connected descriptor cross AI Sudo's exec.
    pub fn open_for_exec(&self) -> io::Result<(&str, UnixStream)> {
        let selector = match &self.source {
            Source::SystemService(unit) => unit,
            Source::UserCompositor(Placement::Session) => "user/session",
            Source::UserCompositor(Placement::UserManager) => "user/user-manager",
        };
        Ok((selector, UnixStream::connect(&self.endpoint)?))
    }
}

impl Source {
    fn parse(selector: &str) -> io::Result<Self> {
        match selector.strip_prefix("user/") {
            Some(placement) => Placement::parse(placement)
                .map(Self::UserCompositor)
                .map_err(|reason| io::Error::new(io::ErrorKind::PermissionDenied, reason)),
            None => {
                super::check_unit(selector)?;
                Ok(Self::SystemService(selector.to_owned()))
            }
        }
    }

    fn attach(&self, endpoint: UnixStream, uid: u32) -> io::Result<(UnixStream, DisplaySession)> {
        match self {
            Self::SystemService(unit) => {
                let guard = DisplaySession::verify(&endpoint, uid, unit)?;
                Ok((endpoint, guard))
            }
            Self::UserCompositor(placement) => {
                DisplaySession::from_connector(endpoint, uid, *placement)
            }
        }
    }
}

impl DisplaySession {
    /// AI Sudo inherits the endpoint on stdin. Verify it before initializing Wayland.
    pub fn from_endpoint(
        endpoint: UnixStream,
        uid: u32,
        selector: &str,
    ) -> io::Result<(UnixStream, Self)> {
        Source::parse(selector)?.attach(endpoint, uid)
    }
}
