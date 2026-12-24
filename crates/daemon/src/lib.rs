//! Public display-lease protocol. No secret input or execution command is accepted.
pub mod logind;
pub mod selection;
mod status;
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
    Notification,
    /// Waiting for physical presence, never an input or an approval.
    Touch,
    Interaction,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Command {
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
            Command::Status { .. } | Command::Reload | Command::WatchOpenPgp => Event::Rejected,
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
                            || (l.kind == Kind::Touch && next.kind == Kind::Interaction)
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
    let mut bytes = Vec::new();
    loop {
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
impl Client {
    pub fn connect(path: &Path) -> io::Result<Self> {
        use std::os::fd::AsRawFd;
        let stream = UnixStream::connect(path)?;
        let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
        let mut size = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        let status = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                &mut cred as *mut _ as *mut _,
                &mut size,
            )
        };
        if status < 0 {
            return Err(io::Error::last_os_error());
        }
        if cred.uid != unsafe { libc::geteuid() } {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        stream.set_read_timeout(Some(std::time::Duration::from_secs(1)))?;
        stream.set_write_timeout(Some(std::time::Duration::from_secs(1)))?;
        Ok(Self {
            reader: BufReader::new(stream),
        })
    }
    pub fn send(&mut self, command: &Command) -> io::Result<Event> {
        serde_json::to_writer(self.reader.get_mut(), command)?;
        self.reader.get_mut().write_all(b"\n")?;
        Ok(serde_json::from_slice(&read_frame(&mut self.reader)?)?)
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
        use std::os::{
            fd::FromRawFd,
            unix::{ffi::OsStrExt, fs::MetadataExt},
        };
        let meta = std::fs::symlink_metadata(path)?;
        if !meta.is_file()
            || !allowed_waiting_file(path, unsafe { libc::geteuid() }, meta.uid(), meta.mode())
        {
            return Err(io::Error::other("unsafe waiting file"));
        }
        let name = std::ffi::CString::new(path.as_os_str().as_bytes())?;
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
        use std::os::fd::AsRawFd;
        let wd = unsafe {
            libc::inotify_add_watch(
                fd.as_raw_fd(),
                name.as_ptr(),
                libc::IN_OPEN
                    | libc::IN_CLOSE_WRITE
                    | libc::IN_CLOSE_NOWRITE
                    | libc::IN_DELETE_SELF
                    | libc::IN_MOVE_SELF
                    | libc::IN_DONT_FOLLOW,
            )
        };
        if wd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { fd })
    }
    /// Nonblocking drain. The caller must already know which operation owns this file.
    pub fn drain(&self) -> io::Result<Vec<TouchEvent>> {
        use std::os::fd::AsRawFd;
        let mut bytes = [0u8; 4096];
        let n = unsafe { libc::read(self.fd.as_raw_fd(), bytes.as_mut_ptr().cast(), bytes.len()) };
        if n < 0 {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::WouldBlock {
                Ok(Vec::new())
            } else {
                Err(e)
            };
        }
        let mut offset = 0;
        let mut events = Vec::new();
        while offset + std::mem::size_of::<libc::inotify_event>() <= n as usize {
            let event = unsafe {
                std::ptr::read_unaligned(bytes.as_ptr().add(offset).cast::<libc::inotify_event>())
            };
            if event.mask
                & (libc::IN_Q_OVERFLOW
                    | libc::IN_IGNORED
                    | libc::IN_DELETE_SELF
                    | libc::IN_MOVE_SELF)
                != 0
            {
                return Err(io::Error::other("waiting observation lost"));
            }
            if event.mask & libc::IN_OPEN != 0 {
                events.push(TouchEvent::Waiting);
            }
            if event.mask & (libc::IN_CLOSE_WRITE | libc::IN_CLOSE_NOWRITE) != 0 {
                events.push(TouchEvent::Ended);
            }
            offset += std::mem::size_of::<libc::inotify_event>() + event.len as usize;
        }
        Ok(events)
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
    fn request(id: &str, kind: Kind) -> Command {
        Command::Request {
            id: id.into(),
            kind,
            deadline_ms: 100,
        }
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
