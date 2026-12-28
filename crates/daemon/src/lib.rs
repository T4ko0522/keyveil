//! Public display-lease protocol. No secret input or execution command is accepted.
#![cfg_attr(not(test), forbid(unsafe_code))]

mod launch;
pub mod lease;
pub use launch::{Launch, Presentation};
pub mod logind;
pub mod selection;
mod status;
pub mod streams;
pub mod touch_hints;
use serde::{Deserialize, Serialize};
pub use status::*;
use std::{
    collections::VecDeque,
    io::{self, BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
};

/// The daemon and its clients must never resolve a socket in a caller's working tree.
pub fn runtime_dir() -> io::Result<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|root| root.is_absolute())
        .map(|root| root.join("keyveil"))
        .ok_or_else(|| io::Error::other("absolute XDG_RUNTIME_DIR required"))
}

pub fn socket_path() -> io::Result<PathBuf> {
    Ok(runtime_dir()?.join("daemon.sock"))
}

/// Allocate a request identifier without requiring a mounted procfs UUID endpoint.
pub fn new_request_id() -> io::Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes)?;
    Ok(uuid::Builder::from_random_bytes(bytes)
        .into_uuid()
        .to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    AgentSudo,
    /// Interactive approval for a remote sudo. Never creates a local permit.
    SshSudo,
    Notification,
    /// Waiting for physical presence, never an input or an approval.
    Touch,
    Interaction,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Command {
    SudoFrame(Option<Presentation>),
    ApproveSudo(Launch),
    ClaimSudo(Launch),
    WatchOpenPgp,
    Request {
        id: String,
        kind: Kind,
        deadline_ms: u64,
    },
    /// Atomically return the display lease and check that submission is still valid.
    FinishInteraction {
        id: String,
    },
    /// Validate an interaction and retain its display lease as a notification.
    ContinueNotification {
        id: String,
    },
    Release {
        id: String,
    },
    Cancel {
        id: String,
    },
    Poll,
    Status {
        watch: bool,
    },
    Reload,
    Focus,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    OpenPgpWaiting,
    Granted { id: String },
    Queued,
    Revoked { id: String },
    Idle,
    Rejected,
    Reloaded,
    Focused,
    Focus { id: String },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevocationReason {
    Cancelled,
    Expired,
    Locked,
}

#[derive(Debug, Clone)]
struct Lease {
    approval: launch::Approval,
    owner: u64,
    id: String,
    kind: Kind,
    continued: bool,
    deadline: u64,
    started: u64,
    revoked: Option<RevocationReason>,
    focus: bool,
    announced: bool,
}
#[derive(Default)]
pub struct Manager {
    active: Option<Lease>,
    queue: VecDeque<Lease>,
    locked: bool,
    lock_generation: u64,
    subscribers: std::collections::HashMap<u64, std::sync::mpsc::SyncSender<Status>>,
    last_status: Option<Status>,
    observed_ms: u64,
}
impl Manager {
    pub fn command(&mut self, owner: u64, command: Command, now: u64) -> Event {
        self.expire(now);
        let event = self.apply(owner, command, now);
        self.publish();
        event
    }
    fn apply(&mut self, owner: u64, command: Command, now: u64) -> Event {
        match command {
            Command::SudoFrame(frame) => self.frame(owner, frame),
            Command::Focus => {
                if let Some(lease) = self
                    .active
                    .as_mut()
                    .filter(|lease| lease.revoked.is_none() && !self.locked)
                {
                    lease.focus = true;
                    Event::Focused
                } else {
                    Event::Rejected
                }
            }
            // Only the socket server can authenticate these operations.
            Command::Status { .. }
            | Command::Reload
            | Command::WatchOpenPgp
            | Command::ApproveSudo(_)
            | Command::ClaimSudo(_) => Event::Rejected,
            Command::Request {
                id,
                kind,
                deadline_ms,
            } => {
                if self.locked
                    || deadline_ms <= now
                    || id.is_empty()
                    || id.len() > 128
                    || self
                        .active
                        .iter()
                        .chain(self.queue.iter())
                        .any(|l| (l.owner == owner) || (kind == Kind::AgentSudo && l.kind == kind))
                {
                    return Event::Rejected;
                }
                let lease = Lease {
                    approval: launch::Approval::default(),
                    owner,
                    id: id.clone(),
                    kind,
                    continued: false,
                    deadline: deadline_ms,
                    started: now,
                    revoked: None,
                    focus: false,
                    announced: self.active.is_none(),
                };
                if self.active.is_none() {
                    self.active = Some(lease);
                    Event::Granted { id }
                } else {
                    self.queue.push_back(lease);
                    Event::Queued
                }
            }
            Command::ContinueNotification { id } => {
                let Some(lease) = self.active.as_mut().filter(|lease| {
                    lease.owner == owner
                        && lease.id == id
                        && lease.kind == Kind::Interaction
                        && lease.revoked.is_none()
                        && !self.locked
                }) else {
                    return Event::Rejected;
                };
                lease.kind = Kind::Notification;
                lease.continued = true;
                Event::Granted { id }
            }
            Command::FinishInteraction { id } => {
                let Some(lease) = self.active.as_ref().filter(|lease| {
                    lease.owner == owner && lease.id == id && lease.kind == Kind::Interaction
                }) else {
                    return Event::Rejected;
                };
                let revoked = lease.revoked;
                self.active = None;
                self.promote();
                if revoked.is_some() {
                    Event::Rejected
                } else {
                    Event::Idle
                }
            }
            Command::Release { id } => {
                if self
                    .active
                    .as_ref()
                    .is_some_and(|l| l.owner == owner && l.id == id)
                {
                    self.active = None;
                    self.promote();
                    Event::Idle
                } else {
                    Event::Rejected
                }
            }
            Command::Cancel { id } => {
                self.queue.retain(|l| !(l.owner == owner && l.id == id));
                if let Some(l) = self
                    .active
                    .as_mut()
                    .filter(|l| l.owner == owner && l.id == id)
                {
                    l.revoked.get_or_insert(RevocationReason::Cancelled);
                    Event::Revoked { id }
                } else {
                    Event::Idle
                }
            }
            Command::Poll => match self.active.as_mut().filter(|l| l.owner == owner) {
                Some(l) if l.revoked.is_some() => Event::Revoked { id: l.id.clone() },
                // A signature may be waiting for physical presence after PIN entry.
                // Yield only the progress panel, never the PIN entry itself. A
                // touch hint must in turn yield to input (e.g. a PIN retry).
                Some(l)
                    if self.queue.iter().any(|next| {
                        (l.continued && next.kind == Kind::Touch)
                            || (l.kind == Kind::Touch
                                && matches!(next.kind, Kind::Interaction | Kind::SshSudo))
                    }) =>
                {
                    l.revoked = Some(RevocationReason::Cancelled);
                    Event::Revoked { id: l.id.clone() }
                }
                Some(l) => {
                    if !l.announced {
                        l.announced = true;
                        Event::Granted { id: l.id.clone() }
                    } else if std::mem::take(&mut l.focus) {
                        Event::Focus { id: l.id.clone() }
                    } else {
                        Event::Granted { id: l.id.clone() }
                    }
                }
                None if self.queue.iter().any(|l| l.owner == owner) => Event::Queued,
                None => Event::Idle,
            },
        }
    }
    /// Inspect an existing sudo grant without consuming its pending focus event.
    pub fn holds_sudo(&self, owner: u64, id: &str, now: u64) -> bool {
        !self.locked
            && self.active.as_ref().is_some_and(|lease| {
                lease.owner == owner
                    && lease.id == id
                    && matches!(lease.kind, Kind::AgentSudo | Kind::SshSudo)
                    && lease.revoked.is_none()
                    && now < lease.deadline
            })
    }
    pub fn revocation_reason(&self, owner: u64) -> Option<RevocationReason> {
        self.active
            .as_ref()
            .filter(|lease| lease.owner == owner)
            .and_then(|lease| lease.revoked)
    }
    pub fn is_locked(&self) -> bool {
        self.locked
    }
    fn promote(&mut self) {
        if !self.locked {
            self.active = self.queue.pop_front();
        }
    }
    pub fn expire(&mut self, now: u64) {
        self.observed_ms = now;
        self.queue.retain(|l| l.deadline > now);
        if let Some(l) = self.active.as_mut().filter(|l| l.deadline <= now) {
            l.revoked.get_or_insert(RevocationReason::Expired);
        }
        self.publish();
    }
    pub fn disconnect(&mut self, owner: u64) {
        self.subscribers.remove(&owner);
        self.queue.retain(|l| l.owner != owner);
        if self.active.as_ref().is_some_and(|l| l.owner == owner) {
            self.active = None;
            self.promote();
        }
        self.publish();
    }
    pub fn lock_generation(&self) -> u64 {
        self.lock_generation
    }
    pub fn set_locked(&mut self, locked: bool) {
        if locked && !self.locked {
            self.lock_generation = self.lock_generation.wrapping_add(1);
        }
        self.locked = locked;
        if locked {
            self.queue.clear();
            if let Some(l) = self.active.as_mut() {
                l.revoked.get_or_insert(RevocationReason::Locked);
            }
        }
        self.publish();
    }
}

pub const MAX_FRAME: usize = 8192;
pub fn read_frame(reader: &mut impl BufRead) -> io::Result<Vec<u8>> {
    read_frame_checked(reader, |_| Ok(()))
}

fn read_frame_checked<R: BufRead>(
    reader: &mut R,
    mut before_read: impl FnMut(&R) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    loop {
        before_read(reader)?;
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let n = buf
            .iter()
            .position(|b| *b == b'\n')
            .map_or(buf.len(), |n| n + 1);
        if bytes.len() + n > MAX_FRAME {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "oversized frame",
            ));
        }
        bytes.extend_from_slice(&buf[..n]);
        reader.consume(n);
        if bytes.last() == Some(&b'\n') {
            return Ok(bytes);
        }
    }
}
pub struct Client {
    reader: BufReader<UnixStream>,
}
/// The system socket forwards only display coordination to the desktop daemon.
pub const CREDENTIAL_LEASE: &str = "/run/keyveil-credential-lease.sock";
impl Client {
    pub fn peer_pid(&self) -> io::Result<i32> {
        Ok(
            rustix::net::sockopt::socket_peercred(self.reader.get_ref())?
                .pid
                .as_raw_nonzero()
                .get(),
        )
    }
    pub fn connect(path: &Path) -> io::Result<Self> {
        let stream = UnixStream::connect(path)?;
        let cred = rustix::net::sockopt::socket_peercred(&stream)?;
        if cred.uid != rustix::process::geteuid() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Self::from_stream(stream)
    }

    pub fn credential_lease() -> io::Result<Self> {
        let stream = UnixStream::connect(CREDENTIAL_LEASE)?;
        let cred = rustix::net::sockopt::socket_peercred(&stream)?;
        if !cred.uid.is_root() || cred.pid.as_raw_nonzero().get() != 1 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Self::from_stream(stream)
    }

    fn from_stream(stream: UnixStream) -> io::Result<Self> {
        stream.set_read_timeout(Some(std::time::Duration::from_secs(1)))?;
        stream.set_write_timeout(Some(std::time::Duration::from_secs(1)))?;
        Ok(Self {
            reader: BufReader::new(stream),
        })
    }
    pub fn send(&mut self, command: &Command) -> io::Result<Event> {
        self.send_checked(command, |_| Ok(()))
    }
    fn send_checked(
        &mut self,
        command: &Command,
        before_read: impl FnMut(&BufReader<UnixStream>) -> io::Result<()>,
    ) -> io::Result<Event> {
        serde_json::to_writer(self.reader.get_mut(), command)?;
        self.reader.get_mut().write_all(b"\n")?;
        let frame = read_frame_checked(&mut self.reader, before_read)?;
        Ok(serde_json::from_slice(&frame)?)
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TouchEvent {
    Waiting,
    Ended,
    Confirmed { request: String },
}
pub fn confirms_touch(event: &TouchEvent, request: &str) -> bool {
    matches!(event, TouchEvent::Confirmed { request: id } if id == request)
}

/// Observes file activity only. Closing a waiting file never proves a touch.
pub struct WaitingFile {
    fd: std::os::fd::OwnedFd,
}

fn allowed_waiting_file(path: &Path, uid: u32, owner: u32, mode: u32) -> bool {
    owner == uid
        || (owner == 0
            && mode & 0o022 == 0
            && path == Path::new(&format!("/run/user/{uid}/pam-u2f-authpending")))
}

impl WaitingFile {
    pub fn watch(path: &Path) -> io::Result<Self> {
        use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::symlink_metadata(path)?;
        if !meta.is_file()
            || !allowed_waiting_file(
                path,
                rustix::process::geteuid().as_raw(),
                meta.uid(),
                meta.mode(),
            )
        {
            return Err(io::Error::other("unsafe waiting file"));
        }
        let fd = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
        inotify::add_watch(
            &fd,
            path,
            WatchFlags::OPEN
                | WatchFlags::CLOSE_WRITE
                | WatchFlags::CLOSE_NOWRITE
                | WatchFlags::DELETE_SELF
                | WatchFlags::MOVE_SELF
                | WatchFlags::DONT_FOLLOW,
        )?;
        Ok(Self { fd })
    }
    /// Nonblocking drain. The caller must already know which operation owns this file.
    pub fn drain(&self) -> io::Result<Vec<TouchEvent>> {
        use rustix::fs::inotify::{ReadFlags, Reader};
        let mut bytes = [std::mem::MaybeUninit::uninit(); 4096];
        let mut reader = Reader::new(&self.fd, &mut bytes);
        let mut events = Vec::new();
        loop {
            let event = match reader.next() {
                Ok(event) => event,
                Err(rustix::io::Errno::AGAIN) => return Ok(events),
                Err(error) => return Err(error.into()),
            };
            let flags = event.events();
            if flags.intersects(
                ReadFlags::QUEUE_OVERFLOW
                    | ReadFlags::IGNORED
                    | ReadFlags::DELETE_SELF
                    | ReadFlags::MOVE_SELF,
            ) {
                return Err(io::Error::other("waiting observation lost"));
            }
            if flags.contains(ReadFlags::OPEN) {
                events.push(TouchEvent::Waiting);
            }
            if flags.intersects(ReadFlags::CLOSE_WRITE | ReadFlags::CLOSE_NOWRITE) {
                events.push(TouchEvent::Ended);
            }
            if reader.is_buffer_empty() {
                return Ok(events);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn root_owned_waiting_file_requires_the_users_pam_u2f_path() {
        let path = Path::new("/run/user/1000/pam-u2f-authpending");
        assert!(allowed_waiting_file(path, 1000, 0, 0o644));
        assert!(!allowed_waiting_file(path, 1001, 0, 0o644));
        assert!(!allowed_waiting_file(path, 1000, 1001, 0o644));
        assert!(!allowed_waiting_file(path, 1000, 0, 0o664));
        assert!(!allowed_waiting_file(path, 1000, 0, 0o646));
        let custom = Path::new("/tmp/pam-u2f-authpending");
        assert!(!allowed_waiting_file(custom, 1000, 0, 0o644));
        assert!(allowed_waiting_file(custom, 1000, 1000, 0o600));
    }
    #[test]
    fn waiting_file_reports_open_close_without_confirming_touch_and_rejects_loss() {
        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let fixture = Fixture(std::env::temp_dir().join(new_request_id().unwrap()));
        std::fs::File::create_new(&fixture.0).unwrap();
        let watch = WaitingFile::watch(&fixture.0).unwrap();
        assert_eq!(watch.drain().unwrap(), []);
        let file = std::fs::File::open(&fixture.0).unwrap();
        assert_eq!(watch.drain().unwrap(), [TouchEvent::Waiting]);
        drop(file);
        assert_eq!(watch.drain().unwrap(), [TouchEvent::Ended]);
        assert_eq!(watch.drain().unwrap(), []);
        std::fs::remove_file(&fixture.0).unwrap();
        assert!(watch.drain().is_err());
    }
    #[test]
    fn waiting_file_does_not_follow_symlinks() {
        let path = std::env::temp_dir().join(new_request_id().unwrap());
        std::os::unix::fs::symlink("/dev/null", &path).unwrap();
        let result = WaitingFile::watch(&path);
        std::fs::remove_file(path).unwrap();
        assert!(result.is_err());
    }
    fn request(id: &str, kind: Kind) -> Command {
        Command::Request {
            id: id.into(),
            kind,
            deadline_ms: 100,
        }
    }
    #[test]
    fn ssh_sudo_gets_the_display_after_touch_and_only_for_its_owner() {
        let mut m = Manager::default();
        m.command(1, request("touch", Kind::Touch), 0);
        assert_eq!(
            m.command(2, request("ssh", Kind::SshSudo), 0),
            Event::Queued
        );
        assert!(!m.holds_sudo(2, "ssh", 1));
        assert!(matches!(
            m.command(1, Command::Poll, 1),
            Event::Revoked { .. }
        ));
        m.disconnect(1);
        assert!(matches!(
            m.command(2, Command::Poll, 2),
            Event::Granted { .. }
        ));
        assert!(m.holds_sudo(2, "ssh", 3));
        assert!(!m.holds_sudo(1, "ssh", 3));
        assert!(!m.holds_sudo(2, "wrong", 3));
        assert!(!m.holds_sudo(2, "ssh", 100));
        m.set_locked(true);
        m.set_locked(false);
        assert!(!m.holds_sudo(2, "ssh", 4));
    }
    #[test]
    fn cancelling_another_id_preserves_queued_request() {
        let mut m = Manager::default();
        m.command(1, request("active", Kind::Interaction), 0);
        m.command(2, request("queued", Kind::Interaction), 0);
        m.command(
            2,
            Command::Cancel {
                id: "different".into(),
            },
            0,
        );
        assert_eq!(m.command(2, Command::Poll, 0), Event::Queued);
    }
    #[test]
    fn lease_requires_release_before_promotion() {
        let mut m = Manager::default();
        assert_eq!(
            m.command(1, request("a", Kind::Interaction), 0),
            Event::Granted { id: "a".into() }
        );
        assert_eq!(
            m.command(2, request("b", Kind::Interaction), 0),
            Event::Queued
        );
        m.expire(100);
        assert_eq!(m.command(2, Command::Poll, 100), Event::Idle);
        assert_eq!(
            m.command(1, Command::Poll, 100),
            Event::Revoked { id: "a".into() }
        );
    }
    #[test]
    fn ownership_and_agent_exclusion() {
        let mut m = Manager::default();
        m.command(1, request("a", Kind::AgentSudo), 0);
        assert_eq!(
            m.command(2, request("b", Kind::AgentSudo), 0),
            Event::Rejected
        );
        assert_eq!(
            m.command(2, Command::Release { id: "a".into() }, 0),
            Event::Rejected
        );
        m.disconnect(1);
        assert_eq!(
            m.command(2, request("b", Kind::AgentSudo), 0),
            Event::Granted { id: "b".into() }
        );
    }
    #[test]
    fn lock_never_reactivates_request() {
        let mut m = Manager::default();
        m.command(1, request("a", Kind::Interaction), 0);
        m.set_locked(true);
        assert_eq!(
            m.command(2, request("b", Kind::Interaction), 0),
            Event::Rejected
        );
        m.set_locked(false);
        assert_eq!(
            m.command(1, Command::Poll, 0),
            Event::Revoked { id: "a".into() }
        );
    }
    #[test]
    fn waiting_end_is_not_touch() {
        assert!(!confirms_touch(&TouchEvent::Ended, "a"));
        assert!(!confirms_touch(
            &TouchEvent::Confirmed {
                request: "b".into()
            },
            "a"
        ));
    }
    #[test]
    fn one_connection_cannot_queue_unbounded_requests() {
        let mut m = Manager::default();
        m.command(1, request("a", Kind::Interaction), 0);
        assert_eq!(
            m.command(1, request("b", Kind::Interaction), 0),
            Event::Rejected
        );
    }
    #[test]
    fn reject_oversized_frame() {
        assert!(read_frame(&mut &vec![b'x'; MAX_FRAME + 1][..]).is_err());
    }
}

#[cfg(test)]
mod focus_tests {
    use super::*;
    fn request(manager: &mut Manager, owner: u64, id: &str) {
        manager.command(
            owner,
            Command::Request {
                id: id.into(),
                kind: Kind::Notification,
                deadline_ms: 1000,
            },
            0,
        );
    }
    #[test]
    fn focus_is_delivered_once_to_the_current_owner() {
        let mut manager = Manager::default();
        assert_eq!(manager.command(9, Command::Focus, 0), Event::Rejected);
        request(&mut manager, 1, "first");
        request(&mut manager, 2, "second");
        assert_eq!(manager.command(9, Command::Focus, 0), Event::Focused);
        assert_eq!(manager.command(2, Command::Poll, 0), Event::Queued);
        assert_eq!(
            manager.command(1, Command::Poll, 0),
            Event::Focus { id: "first".into() }
        );
        assert_eq!(
            manager.command(1, Command::Poll, 0),
            Event::Granted { id: "first".into() }
        );
    }
    #[test]
    fn promoted_owner_receives_grant_before_focus() {
        let mut manager = Manager::default();
        request(&mut manager, 1, "first");
        request(&mut manager, 2, "next");
        manager.disconnect(1);
        assert_eq!(manager.command(9, Command::Focus, 0), Event::Focused);
        assert_eq!(
            manager.command(2, Command::Poll, 0),
            Event::Granted { id: "next".into() }
        );
        assert_eq!(
            manager.command(2, Command::Poll, 0),
            Event::Focus { id: "next".into() }
        );
    }
    #[test]
    fn pending_focus_is_discarded_on_expiry_lock_or_replacement() {
        for transition in 0..3 {
            let mut manager = Manager::default();
            request(&mut manager, 1, "first");
            manager.command(9, Command::Focus, 0);
            match transition {
                0 => manager.expire(1001),
                1 => manager.set_locked(true),
                _ => {
                    manager.disconnect(1);
                    request(&mut manager, 2, "next");
                }
            }
            assert!(!matches!(
                manager.command(1, Command::Poll, 0),
                Event::Focus { .. }
            ));
            assert!(!matches!(
                manager.command(2, Command::Poll, 0),
                Event::Focus { .. }
            ));
        }
    }
}
