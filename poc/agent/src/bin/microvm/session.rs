//! Shared disposable-guest boundary and compositor session.
#[path = "session/broker.rs"]
pub(crate) mod broker;
use std::{
    env, fs,
    os::unix::fs::FileTypeExt,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(crate) const OBSERVE: &str = "/run/keyveil-observation";
pub(crate) const WORK: &str = "/home/fixture/work";
pub(crate) const SW: &str = "/run/current-system/sw/bin";
pub(crate) const LIMIT: Duration = Duration::from_secs(20);

pub(crate) fn allowed(marker: &str, host: &str, links: &[&str]) -> bool {
    marker == "keyveil-test-v1\n" && host == "keyveil-test\n" && links == ["lo"]
}

pub(crate) fn guest_uid() -> Option<String> {
    let links = fs::read_dir("/sys/class/net")
        .ok()?
        .map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect::<Option<Vec<_>>>()?;
    if !allowed(
        &fs::read_to_string("/etc/keyveil-microvm-test").unwrap_or_default(),
        &fs::read_to_string("/proc/sys/kernel/hostname").ok()?,
        &links.iter().map(String::as_str).collect::<Vec<_>>(),
    ) {
        return None;
    }
    let status = fs::read_to_string("/proc/self/status").ok()?;
    Some(
        status
            .lines()
            .find_map(|line| line.strip_prefix("Uid:"))?
            .split_whitespace()
            .nth(1)?
            .into(),
    )
}

pub(crate) fn wait_for(context: &str, mut predicate: impl FnMut() -> bool) {
    let started = Instant::now();
    while !predicate() {
        assert!(started.elapsed() < LIMIT, "timeout {context}");
        thread::sleep(Duration::from_millis(20));
    }
}

pub(crate) struct Process(pub(crate) Child);
impl Process {
    pub(crate) fn wait(&mut self, context: &str) -> ExitStatus {
        self.wait_with_limit(context, LIMIT)
    }
    pub(crate) fn wait_with_limit(&mut self, context: &str, limit: Duration) -> ExitStatus {
        let started = Instant::now();
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status;
            }
            assert!(started.elapsed() < limit, "timeout {context}");
            thread::sleep(Duration::from_millis(20));
        }
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn ready<T>(name: &str, process: &mut Process, mut check: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(process.0.try_wait().unwrap().is_none(), "{name} exited");
        assert!(start.elapsed() < Duration::from_secs(10), "{name} timeout");
        thread::sleep(Duration::from_millis(60));
    }
}

pub(crate) struct Session {
    _daemon: Process,
    _sway: Option<Process>,
    pub(crate) display: PathBuf,
    ipc: PathBuf,
}
impl Session {
    pub(crate) fn start(config: &str) -> Self {
        assert_eq!(env::var("HOME").unwrap(), "/home/fixture");
        assert!(!env::var("XDG_SESSION_ID").unwrap().is_empty());
        let runtime = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap());
        assert_eq!(runtime, Path::new("/run/user/1100"));
        fs::create_dir_all(WORK).unwrap();
        fs::create_dir_all("/home/fixture/.config/keyveil").unwrap();
        fs::write("/home/fixture/.config/keyveil/config.toml", config).unwrap();
        let (sway, display, ipc) = if Path::new("/etc/keyveil-sudo-display").exists() {
            let (display, ipc) = broker::system_display();
            (None, display, ipc)
        } else {
            let config = runtime.join("sway-config");
            fs::write(&config, "xwayland disable\noutput * mode 1280x720\n").unwrap();
            let mut sway = Process(
                Command::new(format!("{SW}/sway"))
                    .env("WLR_BACKENDS", "headless")
                    .env("WLR_HEADLESS_OUTPUTS", "1")
                    .env("WLR_RENDERER", "pixman")
                    .arg("-c")
                    .arg(config)
                    .spawn()
                    .unwrap(),
            );
            let socket = |prefix: &str| {
                fs::read_dir(&runtime)
                    .unwrap()
                    .flatten()
                    .find(|e| {
                        e.file_name().to_string_lossy().starts_with(prefix)
                            && e.file_type().is_ok_and(|t| t.is_socket())
                    })
                    .map(|e| e.path())
            };
            let display = ready("Wayland", &mut sway, || socket("wayland-"));
            let ipc = ready("Sway", &mut sway, || socket("sway-ipc."));
            (Some(sway), display, ipc)
        };
        let command = |program: &Path| {
            let mut cmd = Command::new(program);
            cmd.env("WAYLAND_DISPLAY", &display)
                .env("SWAYSOCK", &ipc)
                .current_dir(WORK)
                .stdin(Stdio::null());
            cmd
        };
        let mut daemon = Process(command(&Path::new(SW).join("keyveild")).spawn().unwrap());
        ready("keyveild", &mut daemon, || {
            let result = command(&Path::new(SW).join("keyveil"))
                .arg("status")
                .output()
                .unwrap();
            (result.status.success() && result.stdout.starts_with(b"Idle ")).then_some(())
        });
        assert!(
            command(&Path::new(SW).join("systemctl"))
                .args(["--user", "is-active", "default.target"])
                .status()
                .unwrap()
                .success()
        );
        println!("KEYVEIL_VM logind=true systemd_user=true wayland=true");
        Self {
            _sway: sway,
            _daemon: daemon,
            display,
            ipc,
        }
    }
    pub(crate) fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .env("WAYLAND_DISPLAY", &self.display)
            .env("SWAYSOCK", &self.ipc)
            .current_dir(WORK)
            .stdin(Stdio::null());
        command
    }
}
