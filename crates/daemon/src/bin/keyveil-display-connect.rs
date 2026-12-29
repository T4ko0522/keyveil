//! Connect to the unique Wayland peer matching the desktop user's pinned executable.
#![forbid(unsafe_code)]

use rustix::{
    fs::{CWD, Dir, Mode, OFlags, ResolveFlags, openat2},
    net::{self, AddressFamily, SocketAddrUnix, SocketFlags, SocketType},
};
use std::{
    ffi::{CStr, OsString},
    fs::{File, Metadata},
    io::{self, Read, Write},
    os::{
        fd::{AsFd, AsRawFd},
        unix::{
            fs::{FileTypeExt, MetadataExt},
            net::UnixStream,
        },
    },
    path::{Path, PathBuf},
    process::ExitCode,
};

const CONFIG: &str = "invalid-configuration";
const SOCKET: &str = "socket-unavailable";
const CONNECT: &str = "connect-failed";

fn parse(args: &[OsString]) -> Result<u32, &'static str> {
    let [user] = args else { return Err(CONFIG) };
    let uid = rustix::process::geteuid().as_raw();
    if uid == 0 || uid == u32::MAX || (user != "--check" && user != uid.to_string().as_str()) {
        return Err(CONFIG);
    }
    Ok(uid)
}

fn identity(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

// Pin the same runtime directory for enumeration and every candidate lookup.
fn open_directory(path: &Path, uid: u32) -> Result<File, &'static str> {
    let directory = File::from(
        openat2(
            CWD,
            path,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )
        .map_err(|_| SOCKET)?,
    );
    if directory.metadata().map_err(|_| SOCKET)?.uid() != uid {
        return Err(SOCKET);
    }
    Ok(directory)
}

// Only a pinned entry known to be outside the policy can be skipped. An
// inspection failure leaves the number of matching sockets unknown.
fn pin_socket(directory: &File, name: &CStr, uid: u32) -> Result<Option<File>, &'static str> {
    let socket = File::from(
        openat2(
            directory,
            name,
            // With O_PATH, inspect a final symlink itself without following it.
            OFlags::PATH | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV | ResolveFlags::BENEATH,
        )
        .map_err(|_| SOCKET)?,
    );
    let metadata = socket.metadata().map_err(|_| SOCKET)?;
    Ok((metadata.uid() == uid && metadata.file_type().is_socket()).then_some(socket))
}

fn connect_pinned(
    directory: &File,
    name: &CStr,
    uid: u32,
    socket: File,
) -> Result<UnixStream, &'static str> {
    let address = SocketAddrUnix::new(format!("/proc/self/fd/{}", socket.as_raw_fd()))
        .map_err(|_| CONNECT)?;
    let stream = UnixStream::from(
        net::socket_with(
            AddressFamily::UNIX,
            SocketType::STREAM,
            SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
            None,
        )
        .map_err(|_| CONNECT)?,
    );
    net::connect(&stream, &address).map_err(|_| CONNECT)?;
    let current = pin_socket(directory, name, uid)?.ok_or(CONNECT)?;
    if identity(&socket.metadata().map_err(|_| CONNECT)?)
        != identity(&current.metadata().map_err(|_| CONNECT)?)
    {
        return Err(CONNECT);
    }
    Ok(stream)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum ExecutableTrust {
    RootManaged,
    ReadOnlyUnder(PathBuf),
}

impl ExecutableTrust {
    fn pin(self, path: &Path) -> Result<File, &'static str> {
        const EXECUTABLE: &str = "untrusted-executable";
        let file = keyveil_core::executable::pin(path).map_err(|_| EXECUTABLE)?;
        if let Self::ReadOnlyUnder(directory) = self {
            if !directory.is_absolute() || directory.parent().is_none() {
                return Err(CONFIG);
            }
            // Check the final target of any administrator-managed symlinks.
            let actual = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
                .map_err(|_| EXECUTABLE)?;
            if !actual
                .parent()
                .is_some_and(|parent| parent.starts_with(directory))
                || file.metadata().map_err(|_| EXECUTABLE)?.mode() & 0o222 != 0
            {
                return Err(EXECUTABLE);
            }
        }
        Ok(file)
    }
}

// Discovery receives the pinned file, never a path to reopen.
struct Profile {
    executable: File,
    placement: String,
}

impl Profile {
    fn load() -> Result<Self, &'static str> {
        let file = keyveil_core::executable::open_config(Path::new("/etc/keyveil/compositor.json"))
            .map_err(|_| CONFIG)?;
        Self::read(file)
    }

    fn read(input: impl Read) -> Result<Self, &'static str> {
        const LIMIT: usize = 16 * 1024;

        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Config {
            executable: PathBuf,
            placement: String,
            trust: ExecutableTrust,
        }

        let json = io::read_to_string(input.take(LIMIT as u64 + 1)).map_err(|_| CONFIG)?;
        if json.len() > LIMIT {
            return Err(CONFIG);
        }
        let config: Config = serde_json::from_str(&json).map_err(|_| CONFIG)?;
        if !matches!(config.placement.as_str(), "session" | "user-manager") {
            return Err(CONFIG);
        }
        Ok(Self {
            executable: config.trust.pin(&config.executable)?,
            placement: config.placement,
        })
    }
}

struct Policy {
    uid: u32,
    executable: File,
}

impl Policy {
    fn serve(&self, directory: &Path, mut broker: &UnixStream) -> Result<(), &'static str> {
        // The broker subscribes to login changes before triggering discovery.
        let mut ready = [0];
        broker.read_exact(&mut ready).map_err(|_| "broker")?;
        if ready != *b"?" {
            return Err("broker");
        }
        let stream = self.discover(directory)?;
        keyveil_daemon::streams::send_one(broker, stream.as_fd()).map_err(|_| "broker")
    }

    fn discover(&self, directory: &Path) -> Result<UnixStream, &'static str> {
        let directory = open_directory(directory, self.uid)?;
        let mut selected = None;
        let mut candidates = 0;
        let entries = Dir::read_from(&directory).map_err(|_| SOCKET)?;
        for (index, entry) in entries.enumerate() {
            // Bound both directory scanning and nonblocking connects. A
            // partial scan can never establish uniqueness.
            if index >= 4096 {
                return Err("discovery-limit");
            }
            let entry = entry.map_err(|_| SOCKET)?;
            let name = entry.file_name();
            let Some(number) = name.to_bytes().strip_prefix(b"wayland-") else {
                continue;
            };
            if number.is_empty() || !number.iter().all(u8::is_ascii_digit) {
                continue;
            }
            candidates += 1;
            if candidates > 32 {
                return Err("discovery-limit");
            }
            let Some(socket) = pin_socket(&directory, name, self.uid)? else {
                continue;
            };
            let stream = connect_pinned(&directory, name, self.uid, socket)?;
            if !self.matches_peer(&stream)? {
                continue;
            }
            if selected.is_some() {
                return Err("ambiguous-display");
            }
            selected = Some(stream);
        }
        let stream = selected.ok_or(SOCKET)?;
        if !self.matches_peer(&stream)? {
            return Err("peer-executable");
        }
        stream.set_nonblocking(false).map_err(|_| CONNECT)?;
        Ok(stream)
    }

    fn matches_peer(&self, stream: &UnixStream) -> Result<bool, &'static str> {
        use nix::sys::socket::{
            getsockopt,
            sockopt::{PeerCredentials, PeerPidfd},
        };
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let peer = getsockopt(stream, PeerCredentials).map_err(|_| "peer-credentials")?;
        if peer.uid() != self.uid {
            return Ok(false);
        }
        if peer.pid() <= 0 {
            return Err("peer-credentials");
        }
        // The kernel returns the original peer's pidfd, even if its numeric PID
        // was recycled. Check liveness after the /proc lookup even when the
        // executable differs, since skipping that peer relies on its identity.
        let pidfd = getsockopt(stream, PeerPidfd).map_err(|_| "peer-pidfd")?;
        let running = std::fs::metadata(format!("/proc/{}/exe", peer.pid()))
            .map_err(|_| "peer-executable")?;
        let trusted = self.executable.metadata().map_err(|_| "peer-executable")?;
        let mut descriptors = [
            PollFd::new(&pidfd, PollFlags::IN),
            PollFd::new(stream, PollFlags::RDHUP),
        ];
        if poll(
            &mut descriptors,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            }),
        ) != Ok(0)
        {
            return Err("peer-disconnected");
        }
        Ok(identity(&running) == identity(&trusted))
    }
}

fn run(args: &[OsString]) -> Result<(), &'static str> {
    use rustix::process::{DumpableBehavior, set_dumpable_behavior};
    let uid = parse(args)?;
    set_dumpable_behavior(DumpableBehavior::NotDumpable).map_err(|_| CONFIG)?;
    let Profile {
        executable,
        placement,
    } = Profile::load()?;
    let policy = Policy { uid, executable };
    let directory = PathBuf::from(format!("/run/user/{uid}"));
    if args[0] == "--check" {
        return keyveil_daemon::logind::DisplaySession::diagnose_user(&placement, || {
            policy.discover(&directory)
        });
    }
    let broker = UnixStream::from(
        io::stdin()
            .as_fd()
            .try_clone_to_owned()
            .map_err(|_| "broker")?,
    );
    policy.serve(&directory, &broker)
}

fn dispatch(args: &[OsString], mut output: impl Write) -> ExitCode {
    let result = run(args);
    if args.first().is_some_and(|arg| arg == "--check") {
        let message = result.err().unwrap_or("ok");
        let _ = writeln!(output, "{message}");
    }
    if result.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    dispatch(&args, io::stdout().lock())
}

#[cfg(test)]
#[path = "display_connect/tests.rs"]
mod tests;
