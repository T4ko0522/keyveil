//! Runs only inside the disposable VM. All responses are fixture values.
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{fs::MetadataExt, net::UnixStream, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::atomic::{AtomicU8, Ordering},
    time::{Duration, Instant},
};

const BROKER: &str = "/run/keyveil-systemd-agent.sock";
const DIRECTORY: &str = "/run/systemd/ask-password";
static STAGE: AtomicU8 = AtomicU8::new(0);

unsafe extern "C" {
    fn setgroups(count: usize, groups: *const u32) -> i32;
    fn setgid(gid: u32) -> i32;
    fn setuid(uid: u32) -> i32;
}

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait(mut process: Process) -> Output {
    let deadline = Instant::now() + Duration::from_secs(12);
    while process.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "fixture process timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut stdout = Vec::new();
    process
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut stdout)
        .unwrap();
    let status = process.0.wait().unwrap();
    Output {
        status,
        stdout,
        stderr: Vec::new(),
    }
}

fn start_query() -> (Process, PathBuf) {
    let process = Process(
        Command::new(std::env::var_os("KEYVEIL_VM_ASK_PASSWORD").unwrap())
            .args(["--system", "--no-tty", "--timeout=20", "fixture"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let pid = format!("PID={}", process.0.id());
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Ok(entries) = fs::read_dir(DIRECTORY) {
            for entry in entries.flatten() {
                if entry.file_name().as_encoded_bytes().starts_with(b"ask.")
                    && fs::read_to_string(entry.path())
                        .is_ok_and(|text| text.lines().any(|line| line == pid))
                {
                    return (process, entry.path());
                }
            }
        }
        assert!(Instant::now() < deadline, "root request not published");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn as_user(uid: u32, mode: &str, file: &Path) -> Process {
    let username = if uid == 1001 { "fixture1" } else { "fixture2" };
    let groups = fs::read_to_string("/etc/group")
        .unwrap()
        .lines()
        .filter_map(|line| {
            let fields = line.split(':').collect::<Vec<_>>();
            (fields.len() == 4 && fields[3].split(',').any(|name| name == username))
                .then(|| fields[2].parse::<u32>().unwrap())
        })
        .collect::<Vec<_>>();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args([mode, file.file_name().unwrap().to_str().unwrap()]);
    command.stdout(Stdio::piped());
    unsafe {
        command.pre_exec(move || {
            if setgroups(groups.len(), groups.as_ptr()) != 0 {
                return Err(io::Error::last_os_error());
            }
            if setgid(uid) != 0 || setuid(uid) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Process(command.spawn().unwrap())
}

fn connect(name: &str) -> io::Result<BufReader<UnixStream>> {
    let mut stream = UnixStream::connect(BROKER)?;
    stream.set_read_timeout(Some(Duration::from_secs(4)))?;
    stream.set_write_timeout(Some(Duration::from_secs(4)))?;
    writeln!(stream, "{name}")?;
    Ok(BufReader::new(stream))
}

fn receive(name: &str) -> BufReader<UnixStream> {
    STAGE.store(1, Ordering::Relaxed);
    let mut stream = connect(name).unwrap();
    STAGE.store(2, Ordering::Relaxed);
    let mut header = String::new();
    stream.read_line(&mut header).unwrap();
    let values = header
        .split_whitespace()
        .map(|s| s.parse::<u64>().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(values.len(), 5, "invalid broker header");
    STAGE.store(3, Ordering::Relaxed);
    assert!(values[4] <= 65536, "oversized request");
    let mut body = vec![0; values[4] as usize];
    stream.read_exact(&mut body).unwrap();
    let file = Path::new(DIRECTORY).join(name);
    STAGE.store(4, Ordering::Relaxed);
    assert_eq!(body, fs::read(&file).unwrap(), "broker changed request");
    let request = fs::symlink_metadata(&file).unwrap();
    assert_eq!((values[0], values[1]), (request.dev(), request.ino()));
    assert_eq!(request.uid(), 0, "request must be root-owned");
    let text = String::from_utf8(body).unwrap();
    let socket = text
        .lines()
        .find_map(|line| line.strip_prefix("Socket="))
        .unwrap();
    let socket = fs::symlink_metadata(socket).unwrap();
    assert_eq!((values[2], values[3]), (socket.dev(), socket.ino()));
    assert_eq!(socket.uid(), 0, "reply socket must be root-owned");
    stream
}

fn user(mode: &str, name: &str) {
    if mode == "deny" {
        match connect(name) {
            Ok(mut stream) => {
                let mut byte = [0];
                match stream.read(&mut byte) {
                    Ok(0) => {}
                    Err(error) if error.kind() == io::ErrorKind::ConnectionReset => {}
                    _ => panic!("unauthorized connection was not refused"),
                }
            }
            Err(error) => assert!(
                matches!(
                    error.kind(),
                    io::ErrorKind::PermissionDenied
                        | io::ErrorKind::BrokenPipe
                        | io::ErrorKind::ConnectionReset
                ),
                "unauthorized client failed for an unexpected reason"
            ),
        }
        return;
    }
    let mut stream = receive(name);
    STAGE.store(5, Ordering::Relaxed);
    let packet = if mode == "answer" {
        b"+fixture-value".as_slice()
    } else {
        b"-".as_slice()
    };
    stream
        .get_mut()
        .write_all(&(packet.len() as u16).to_be_bytes())
        .unwrap();
    stream.get_mut().write_all(packet).unwrap();
    stream.get_mut().flush().unwrap();
    let mut response = [0];
    // Waiting for EOF keeps this process alive until the service consumes the packet.
    let _ = stream.read(&mut response);
}

fn run() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if let [mode, name] = args.as_slice() {
        user(mode, name);
        return;
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while !Path::new(BROKER).exists() {
        assert!(Instant::now() < deadline, "broker socket not published");
        std::thread::sleep(Duration::from_millis(10));
    }
    for mode in ["answer", "cancel"] {
        STAGE.store(10, Ordering::Relaxed);
        let (query, file) = start_query();
        let started = Instant::now();
        assert!(
            wait(as_user(1001, mode, &file)).status.success(),
            "authorized client failed"
        );
        let output = wait(query);
        STAGE.store(11, Ordering::Relaxed);
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "response was not delivered before the query timeout"
        );
        assert_eq!(
            output.status.success(),
            mode == "answer",
            "root request returned unexpected status"
        );
        assert_eq!(
            output.stdout,
            if mode == "answer" {
                b"fixture-value\n".as_slice()
            } else {
                b"".as_slice()
            }
        );
        assert!(!file.exists(), "request not cleaned up");
        println!("KEYVEIL_PASSWORD_VM uid=1001 {mode}=true");
    }
    let (mut query, file) = start_query();
    assert!(wait(as_user(1002, "deny", &file)).status.success());
    assert!(
        query.0.try_wait().unwrap().is_none(),
        "unauthorized user changed request"
    );
    query.0.kill().unwrap();
    assert!(wait(query).stdout.is_empty());
    println!("KEYVEIL_PASSWORD_VM uid=1002 denied=true");
    println!("KEYVEIL_PASSWORD_VM_SUCCESS");
}

fn main() {
    if std::panic::catch_unwind(run).is_err() {
        eprintln!(
            "KEYVEIL_PASSWORD_VM failure-stage={}",
            STAGE.load(Ordering::Relaxed)
        );
        std::process::exit(1);
    }
}
