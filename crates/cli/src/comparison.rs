//! Session-local command comparison. The broker retains commands only in memory.
use keyveil_agent::Invocation;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    hash::{Hash, Hasher},
    io::{self, BufRead, BufReader, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            fs::{MetadataExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub previous: Option<String>,
    pub current: Option<String>,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Comparison {
    pub executable: Option<Change>,
    pub arguments: Vec<(usize, Change)>,
}
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Scope {
    pid: u32,
    started: u64,
    harness: String,
    session: String,
}
#[derive(Clone, PartialEq, Eq)]
struct Literal {
    executable: String,
    arguments: Vec<String>,
}
#[derive(Default)]
struct Memory(HashMap<Directory, Literal>);
#[derive(Hash, PartialEq, Eq)]
struct Directory {
    path: PathBuf,
    device: u64,
    inode: u64,
}
#[cfg(test)]
impl From<&str> for Directory {
    fn from(path: &str) -> Self {
        Self {
            path: path.into(),
            device: 0,
            inode: 0,
        }
    }
}
#[cfg(test)]
impl From<String> for Directory {
    fn from(path: String) -> Self {
        Self {
            path: path.into(),
            device: 0,
            inode: 0,
        }
    }
}
impl Directory {
    fn read(pid: u32) -> io::Result<Self> {
        let link = PathBuf::from(format!("/proc/{pid}/cwd"));
        let metadata = fs::metadata(&link)?;
        Ok(Self {
            path: fs::read_link(link)?,
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }
}
impl Memory {
    fn record(&mut self, cwd: Directory, command: Literal) -> Option<Comparison> {
        let size = |literal: &Literal| {
            literal.executable.len() + literal.arguments.iter().map(String::len).sum::<usize>()
        };
        if size(&command) > 16384 {
            self.0.remove(&cwd);
            return None;
        }
        if self.0.len() >= 16 && !self.0.contains_key(&cwd)
            || self.0.values().map(size).sum::<usize>() + size(&command) > 131072
        {
            self.0.clear();
        }
        let old = self.0.insert(cwd, command.clone())?;
        let executable = (old.executable != command.executable).then_some(Change {
            previous: Some(old.executable),
            current: Some(command.executable),
        });
        let arguments = (0..old.arguments.len().max(command.arguments.len()))
            .filter_map(|index| {
                let previous = old.arguments.get(index).cloned();
                let current = command.arguments.get(index).cloned();
                (previous != current).then_some((index, Change { previous, current }))
            })
            .collect();
        Some(Comparison {
            executable,
            arguments,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn literal(executable: &str, arguments: &[&str]) -> Literal {
        Literal {
            executable: executable.into(),
            arguments: arguments.iter().map(|s| (*s).into()).collect(),
        }
    }
    #[test]
    fn comparisons_are_scoped_to_working_directory_and_keep_literal_boundaries() {
        let mut memory = Memory::default();
        assert!(
            memory
                .record("/a".into(), literal("/bin/a", &["a b", ""]))
                .is_none()
        );
        assert!(
            memory
                .record("/b".into(), literal("/bin/b", &["other"]))
                .is_none()
        );
        let result = memory
            .record("/a".into(), literal("/bin/b", &["a", "b", ""]))
            .unwrap();
        assert_eq!(result.arguments.len(), 3);
        assert_eq!(result.arguments[0].1.previous.as_deref(), Some("a b"));
        assert_eq!(result.arguments[2].1.previous, None);
        assert!(result.executable.is_some());
    }
    #[test]
    fn replacement_directory_at_same_path_does_not_reuse_previous_command() {
        let mut memory = Memory::default();
        let cwd = |inode| Directory {
            path: "/same-path".into(),
            device: 1,
            inode,
        };
        assert!(memory.record(cwd(1), literal("/bin/a", &[])).is_none());
        assert!(memory.record(cwd(2), literal("/bin/b", &[])).is_none());
    }
    #[test]
    fn oversized_commands_and_evicted_directories_have_no_previous_value() {
        let mut memory = Memory::default();
        memory.record("/a".into(), literal("/bin/a", &["old"]));
        assert!(
            memory
                .record(
                    "/a".into(),
                    Literal {
                        executable: "x".repeat(16385),
                        arguments: vec![]
                    }
                )
                .is_none()
        );
        assert!(
            memory
                .record("/a".into(), literal("/bin/a", &["next"]))
                .is_none()
        );
        for index in 0..17 {
            memory.record(format!("/dir-{index}").into(), literal("/bin/a", &[]));
        }
        assert!(memory.record("/a".into(), literal("/bin/a", &[])).is_none());
    }
    #[test]
    fn wire_frames_are_bounded_and_unknown_peers_are_rejected() {
        let (mut writer, reader) = UnixStream::pair().unwrap();
        timeouts(&reader).unwrap();
        let thread = std::thread::spawn(move || {
            let _ = writer.write_all(&vec![b'x'; LIMIT + 1]);
        });
        assert!(frame(&reader).is_err());
        drop(reader);
        thread.join().unwrap();
        let (_client, mut server) = UnixStream::pair().unwrap();
        let expected = Scope {
            pid: 0,
            started: 0,
            harness: "codex".into(),
            session: "different".into(),
        };
        let mut memory = Memory::default();
        assert!(exchange(&mut server, &expected, &mut memory).is_err());
        assert!(memory.0.is_empty());
    }
    #[test]
    fn process_stat_uses_start_time_after_command_with_spaces() {
        let stat = "17 (a ) b) S 42 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 999 20";
        assert_eq!(process_stat(stat), Some((42, 999)));
    }
}

const LIMIT: usize = 65536;
fn process_stat(value: &str) -> Option<(u32, u64)> {
    let fields: Vec<_> = value.rsplit_once(')')?.1.split_whitespace().collect();
    Some((fields.get(1)?.parse().ok()?, fields.get(19)?.parse().ok()?))
}
fn stat(pid: u32) -> Option<(u32, u64)> {
    process_stat(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}
fn marker(harness: &str) -> Option<&'static str> {
    match harness {
        "codex" => Some("CODEX_THREAD_ID"),
        "claude" => Some("CLAUDE_CODE_SESSION_ID"),
        "opencode" => Some("OPENCODE_SESSION_ID"),
        "pi" => Some("PI_SESSION_ID"),
        "gemini" => Some("GEMINI_SESSION_ID"),
        _ => None,
    }
}
fn scope(pid: u32) -> Option<Scope> {
    let mut ancestor = pid;
    for _ in 0..64 {
        let (parent, started) = stat(ancestor)?;
        let executable = fs::read_link(format!("/proc/{ancestor}/exe")).ok()?;
        let name = executable
            .file_name()?
            .to_str()?
            .trim_start_matches('.')
            .trim_end_matches("-wrapped");
        let marker = match name {
            "codex" => Some(("codex", "CODEX_THREAD_ID")),
            "claude" => Some(("claude", "CLAUDE_CODE_SESSION_ID")),
            "opencode" => Some(("opencode", "OPENCODE_SESSION_ID")),
            "pi" => Some(("pi", "PI_SESSION_ID")),
            "gemini" => Some(("gemini", "GEMINI_SESSION_ID")),
            _ => None,
        };
        if let Some((harness, marker)) = marker {
            if harness == "codex"
                && fs::read(format!("/proc/{ancestor}/cmdline"))
                    .ok()?
                    .split(|b| *b == 0)
                    .any(|arg| arg == b"app-server")
            {
                return None;
            }
            use std::io::Read;
            let mut bytes = Vec::new();
            fs::File::open(format!("/proc/{pid}/environ"))
                .ok()?
                .take(1048577)
                .read_to_end(&mut bytes)
                .ok()?;
            if bytes.len() > 1048576 {
                bytes.fill(0);
                return None;
            }
            let prefix = format!("{marker}=");
            let values: Vec<_> = bytes
                .split(|b| *b == 0)
                .filter_map(|value| value.strip_prefix(prefix.as_bytes()))
                .collect();
            let session = if values.len() == 1 && !values[0].is_empty() && values[0].len() <= 256 {
                std::str::from_utf8(values[0]).ok().map(str::to_owned)
            } else {
                None
            };
            bytes.fill(0);
            return Some(Scope {
                pid: ancestor,
                started,
                harness: harness.into(),
                session: session?,
            });
        }
        if parent == 0 || parent == ancestor {
            return None;
        }
        ancestor = parent;
    }
    None
}
fn broker_scope(pid: u32) -> Option<Scope> {
    let arguments = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let arguments: Vec<_> = arguments.split(|byte| *byte == 0).collect();
    if *arguments.get(1)? != b"comparison-server" {
        return None;
    }
    let anchor: u32 = std::str::from_utf8(arguments.get(2)?).ok()?.parse().ok()?;
    let started: u64 = std::str::from_utf8(arguments.get(3)?).ok()?.parse().ok()?;
    if stat(anchor)?.1 != started {
        return None;
    }
    // Resolve the anchor's executable, but obtain the session marker from the broker.
    let executable = fs::read_link(format!("/proc/{anchor}/exe")).ok()?;
    let name = executable
        .file_name()?
        .to_str()?
        .trim_start_matches('.')
        .trim_end_matches("-wrapped");
    if name == "codex"
        && fs::read(format!("/proc/{anchor}/cmdline"))
            .ok()?
            .split(|b| *b == 0)
            .any(|arg| arg == b"app-server")
    {
        return None;
    }
    let (harness, marker) = match name {
        "codex" => ("codex", "CODEX_THREAD_ID"),
        "claude" => ("claude", "CLAUDE_CODE_SESSION_ID"),
        "opencode" => ("opencode", "OPENCODE_SESSION_ID"),
        "pi" => ("pi", "PI_SESSION_ID"),
        "gemini" => ("gemini", "GEMINI_SESSION_ID"),
        _ => return None,
    };
    use std::io::Read;
    let mut bytes = Vec::new();
    fs::File::open(format!("/proc/{pid}/environ"))
        .ok()?
        .take(1048577)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 1048576 {
        bytes.fill(0);
        return None;
    }
    let prefix = format!("{marker}=");
    let values: Vec<_> = bytes
        .split(|byte| *byte == 0)
        .filter_map(|value| value.strip_prefix(prefix.as_bytes()))
        .collect();
    let session = if values.len() == 1 && !values[0].is_empty() && values[0].len() <= 256 {
        std::str::from_utf8(values[0]).ok().map(str::to_owned)
    } else {
        None
    };
    bytes.fill(0);
    Some(Scope {
        pid: anchor,
        started,
        harness: harness.into(),
        session: session?,
    })
}
fn peer(stream: &UnixStream) -> io::Result<u32> {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of_val(&cred) as libc::socklen_t;
    if unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut _ as *mut _,
            &mut length,
        )
    } == -1
    {
        return Err(io::Error::last_os_error());
    }
    if cred.uid != unsafe { libc::geteuid() } || cred.pid <= 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(cred.pid as u32)
}
fn endpoint(scope: &Scope) -> io::Result<PathBuf> {
    let root = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").ok_or(io::ErrorKind::NotFound)?);
    let metadata = fs::symlink_metadata(&root)?;
    if !root.is_absolute()
        || !metadata.is_dir()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o077 != 0
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    scope.hash(&mut hash);
    Ok(root.join(format!(
        "keyveil-comparison-{}-{:016x}.sock",
        scope.pid,
        hash.finish()
    )))
}
fn connect(path: &Path) -> io::Result<UnixStream> {
    use std::os::unix::ffi::OsStrExt;
    let path = path.as_os_str().as_bytes();
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if path.len() >= address.sun_path.len() || path.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (target, byte) in address.sun_path.iter_mut().zip(path) {
        *target = *byte as libc::c_char;
    }
    let fd = unsafe {
        libc::socket(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
        )
    };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    let stream = unsafe { UnixStream::from_raw_fd(fd) };
    if unsafe {
        libc::connect(
            fd,
            &address as *const _ as *const libc::sockaddr,
            std::mem::size_of_val(&address) as libc::socklen_t,
        )
    } == -1
    {
        return Err(io::Error::last_os_error());
    }
    stream.set_nonblocking(false)?;
    Ok(stream)
}
fn frame(stream: &UnixStream) -> io::Result<Value> {
    use std::io::Read;
    let mut bytes = Vec::new();
    BufReader::new(stream)
        .take(LIMIT as u64 + 1)
        .read_until(b'\n', &mut bytes)?;
    if bytes.len() > LIMIT || !bytes.ends_with(b"\n") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    serde_json::from_slice(&bytes).map_err(|_| io::ErrorKind::InvalidData.into())
}
fn send(stream: &mut UnixStream, value: &Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() >= LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    stream.write_all(&bytes)?;
    stream.write_all(b"\n")
}
fn timeouts(stream: &UnixStream) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_millis(300)))?;
    stream.set_write_timeout(Some(Duration::from_millis(300)))
}
fn parse_command(value: Value) -> Option<Literal> {
    let object = value.as_object()?;
    if object.len() != 2 {
        return None;
    }
    Some(Literal {
        executable: object.get("executable")?.as_str()?.into(),
        arguments: object
            .get("arguments")?
            .as_array()?
            .iter()
            .map(|v| v.as_str().map(str::to_owned))
            .collect::<Option<_>>()?,
    })
}
fn change(value: &Value) -> Option<Change> {
    let strings = value.as_array()?;
    if strings.len() != 2 {
        return None;
    }
    fn text(value: &Value) -> Option<Option<String>> {
        if value.is_null() {
            Some(None)
        } else {
            Some(Some(value.as_str()?.into()))
        }
    }
    Some(Change {
        previous: text(&strings[0])?,
        current: text(&strings[1])?,
    })
}
/// Records this command and returns only the preceding literal differences.
pub fn previous(inv: &Invocation) -> Option<Comparison> {
    previous_inner(inv).ok().flatten()
}
fn previous_inner(inv: &Invocation) -> io::Result<Option<Comparison>> {
    let expected = scope(std::process::id()).ok_or(io::ErrorKind::NotFound)?;
    if fs::read_link("/proc/self/cwd")? != inv.cwd {
        return Ok(None);
    }
    let socket = endpoint(&expected)?;
    let mut stream = match connect(&socket) {
        Ok(stream) => stream,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Command::new(std::env::current_exe()?)
                .arg("comparison-server")
                .arg(expected.pid.to_string())
                .arg(expected.started.to_string())
                .current_dir("/")
                .env_clear()
                .env(
                    "XDG_RUNTIME_DIR",
                    std::env::var_os("XDG_RUNTIME_DIR").ok_or(io::ErrorKind::NotFound)?,
                )
                .env(
                    marker(&expected.harness).ok_or(io::ErrorKind::InvalidData)?,
                    &expected.session,
                )
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            let start = Instant::now();
            loop {
                if let Ok(stream) = connect(&socket) {
                    break stream;
                }
                if start.elapsed() >= Duration::from_millis(300) {
                    return Ok(None);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        Err(error) => return Err(error),
    };
    timeouts(&stream)?;
    let server = peer(&stream)?;
    if fs::read_link(format!("/proc/{server}/exe"))? != std::env::current_exe()?
        || broker_scope(server).as_ref() != Some(&expected)
    {
        return Ok(None);
    }
    let args = fs::read(format!("/proc/{server}/cmdline"))?;
    if args.split(|b| *b == 0).nth(1) != Some(b"comparison-server".as_slice()) {
        return Ok(None);
    }
    send(
        &mut stream,
        &json!({"executable":inv.executable,"arguments":inv.arguments}),
    )?;
    let value = frame(&stream)?;
    if value.is_null() {
        return Ok(None);
    }
    let executable = if value["executable"].is_null() {
        None
    } else {
        Some(change(&value["executable"]).ok_or(io::ErrorKind::InvalidData)?)
    };
    let arguments = value["arguments"]
        .as_array()
        .ok_or(io::ErrorKind::InvalidData)?
        .iter()
        .map(|item| Some((item.get(0)?.as_u64()? as usize, change(item.get(1)?)?)))
        .collect::<Option<Vec<_>>>()
        .ok_or(io::ErrorKind::InvalidData)?;
    Ok(Some(Comparison {
        executable,
        arguments,
    }))
}
/// Internal broker entry point. No command arguments are accepted on its command line.
pub fn serve() -> io::Result<()> {
    let limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let expected = broker_scope(std::process::id()).ok_or(io::ErrorKind::NotFound)?;
    let socket = endpoint(&expected)?;
    let listener = UnixListener::bind(&socket)?;
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    let mut memory = Memory::default();
    while stat(expected.pid).is_some_and(|(_, started)| started == expected.started) {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = exchange(&mut stream, &expected, &mut memory);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20))
            }
            Err(_) => break,
        }
    }
    drop(listener);
    fs::remove_file(socket)
}
fn exchange(stream: &mut UnixStream, expected: &Scope, memory: &mut Memory) -> io::Result<()> {
    timeouts(stream)?;
    let pid = peer(stream)?;
    let started = stat(pid).ok_or(io::ErrorKind::NotFound)?.1;
    if scope(pid).as_ref() != Some(expected)
        || fs::read_link(format!("/proc/{pid}/exe"))? != std::env::current_exe()?
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let cwd = Directory::read(pid)?;
    let command = parse_command(frame(stream)?).ok_or(io::ErrorKind::InvalidData)?;
    if scope(pid).as_ref() != Some(expected) || Directory::read(pid)? != cwd {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if stat(pid).is_none_or(|(_, current)| current != started) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let value = memory.record(cwd, command).map_or(Value::Null, |comparison| {
        let encode = |change: Change| json!([change.previous, change.current]);
        json!({"executable": comparison.executable.map(encode), "arguments": comparison.arguments.into_iter().map(|(index,change)| json!([index,encode(change)])).collect::<Vec<_>>()})
    });
    send(stream, &value)
}

#[cfg(test)]
mod process_tests {
    use super::*;
    /// Compile a Rust harness with a native codex parent and separate CLI processes.
    #[test]
    #[ignore = "requires rustc and the current target dependency artifacts"]
    fn broker_cross_process_scope_and_lifetime() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
        let source = root.join("fixture.rs");
        let module = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/comparison.rs");
        fs::write(&source, format!(r###"
#[path = {module:?}] mod comparison;
use std::{{env,process::Command,path::PathBuf}};
fn main() {{
 let args: Vec<String> = env::args().collect();
 if args.get(1).map(String::as_str) == Some("comparison-server") {{comparison::serve().unwrap();return;}}
 if args.get(1).map(String::as_str) == Some("request") {{
   let inv = keyveil_agent::Invocation::parse(&["--impact".into(), "test".into(), "--".into(), "/bin/echo".into(), args[2].clone()],env::current_dir().unwrap()).unwrap();
   let result = comparison::previous(&inv);
   println!("{{}}", if result.is_some() {{"previous"}} else {{"none"}});return;
 }}
 let root = PathBuf::from(&args[1]);
 let probe = root.join("probe");
 let request = |session: &str, cwd: &str, arg: &str| {{
   let output = Command::new(&probe).args(["request",arg]).current_dir(root.join(cwd)).env_clear().env("CODEX_THREAD_ID",session).env("XDG_RUNTIME_DIR",&root).output().unwrap();
   assert!(output.status.success(), "{{:?}}",output);
   String::from_utf8(output.stdout).unwrap()
 }};
 assert_eq!(request("A","a","first"), "none\n");
 assert_eq!(request("A","a","second"), "previous\n");
 assert_eq!(request("B","a","different-session"), "none\n");
 assert_eq!(request("A","b","different-cwd"), "none\n");
 assert_eq!(request("A","a","third"), "previous\n");
 for entry in std::fs::read_dir(&root).unwrap().filter_map(Result::ok).filter(|entry|entry.file_name().to_string_lossy().ends_with(".sock")) {{
   use std::os::fd::AsRawFd;
   let stream = std::os::unix::net::UnixStream::connect(entry.path()).unwrap();
   let mut credentials: libc::ucred = unsafe {{ std::mem::zeroed() }};
   let mut length = std::mem::size_of_val(&credentials) as libc::socklen_t;
   assert_eq!(unsafe {{libc::getsockopt(stream.as_raw_fd(),libc::SOL_SOCKET,libc::SO_PEERCRED,&mut credentials as *mut _ as *mut _,&mut length)}},0);
   assert_eq!(std::fs::read_link(format!("/proc/{{}}/cwd",credentials.pid)).unwrap(),PathBuf::from("/"));
   let environment = std::fs::read(format!("/proc/{{}}/environ",credentials.pid)).unwrap();
   for variable in environment.split(|byte|*byte==0).filter(|variable|!variable.is_empty()) {{
     assert!(variable.starts_with(b"CODEX_THREAD_ID=") || variable.starts_with(b"XDG_RUNTIME_DIR="));
   }}
 }}

}}
"###)).unwrap();
        let deps = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let mut compiler = Command::new("rustc");
        compiler
            .args(["--edition=2024"])
            .arg(&source)
            .arg("-o")
            .arg(root.join("codex"))
            .arg("-L")
            .arg(format!("dependency={}", deps.display()));
        for name in ["keyveil_agent", "serde_json", "libc"] {
            let artifact = fs::read_dir(&deps)
                .unwrap()
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(&format!("lib{name}-"))
                        && path
                            .extension()
                            .is_some_and(|extension| extension == "rlib")
                })
                .max_by_key(|path| fs::metadata(path).unwrap().modified().unwrap())
                .unwrap();
            compiler
                .arg("--extern")
                .arg(format!("{name}={}", artifact.display()));
        }
        assert!(compiler.status().unwrap().success());
        fs::copy(root.join("codex"), root.join("probe")).unwrap();
        fs::create_dir(root.join("a")).unwrap();
        fs::create_dir(root.join("b")).unwrap();
        assert!(
            Command::new(root.join("codex"))
                .arg(root)
                .status()
                .unwrap()
                .success()
        );
        let start = Instant::now();
        while fs::read_dir(root)
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().ends_with(".sock"))
        {
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "broker survived its session parent"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
