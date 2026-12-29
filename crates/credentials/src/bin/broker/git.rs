//! Git's HTTPS transport and all credential helpers run in a private, empty
//! environment. The desktop only speaks upload-pack or receive-pack to an
//! ephemeral bare repository. A push is acknowledged only after publication.
use super::{
    Child, Target,
    authority::{self, Process},
    channel::Listener,
    render::Renderer,
};
use keyveil_core::host::Program;
use keyveil_credentials::managed::{
    DENIED, Event, LIMIT, Role, dialog,
    git::{Direction, Operation, Policy, REPOSITORY},
    wire,
};
use keyveil_daemon::logind::DisplaySession;
use std::{
    env,
    fs::{self, File},
    io::{self, Write},
    os::{
        fd::OwnedFd,
        unix::{fs::symlink, net::UnixStream},
    },
    path::Path,
    process::{self, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Job<'a> {
    target: &'a Target,
    guard: &'a DisplaySession,
    listener: Listener,
    title: String,
}

impl Job<'_> {
    fn execute(&self, mut cmd: Command, active: &impl Fn() -> bool) -> io::Result<()> {
        let authorize = || self.guard.revalidate() && active();
        if !authorize() {
            return Err(DENIED.into());
        }
        let mut child = Child(cmd.spawn()?);
        let issuer = Process::new(child.0.id())?;
        let mut ui = None::<(Renderer, UnixStream, Process)>;
        loop {
            if !active() {
                return Err(DENIED.into());
            }
            if let Some(status) = child.0.try_wait()? {
                return if status.success() && authorize() {
                    Ok(())
                } else {
                    Err(DENIED.into())
                };
            }
            if let Some((panel, socket, adapter)) = ui.as_mut() {
                let valid = || {
                    adapter.matches(socket)
                        && authority::connected(socket)
                        && self.listener.issued(&issuer, socket).unwrap_or(false)
                };
                if !valid()
                    || panel
                        .tick(|| self.guard.revalidate(), || active() && valid())?
                        .is_some()
                {
                    ui.take();
                }
            }
            if ui.is_none()
                && let Some((socket, adapter, kind)) = self.listener.next(&issuer)?
            {
                if kind != b'P' || !active() {
                    return Err(DENIED.into());
                }
                ui = Some((
                    Renderer::for_operation(self.target, self.guard, &socket, &self.title)?,
                    socket,
                    adapter,
                ));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn command(dir: &Path, url: &str, ca: &str) -> io::Result<Command> {
    let helper = env::current_exe()?.with_file_name("keyveil-git-askpass");
    // Git executes credential.helper through a shell. Only the installed,
    // literal helper path is allowed there, never the URL, refs or user data.
    let helper = helper
        .to_str()
        .filter(|s| {
            s.bytes()
                .all(|b| b"/._+-".contains(&b) || b.is_ascii_alphanumeric())
        })
        .ok_or(DENIED)?;
    let mut cmd = Command::new(Program::Git.path());
    cmd.env_clear()
        .current_dir(dir)
        .env("HOME", dir)
        .env("XDG_CACHE_HOME", dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "https")
        .env("GIT_SSL_CAINFO", ca)
        .env(REPOSITORY, url)
        .env(dialog::OWNER, process::id().to_string())
        .args([
            "-c",
            "http.sslVerify=true",
            "-c",
            "http.followRedirects=false",
            "-c",
            "credential.useHttpPath=true",
            "-c",
            "credential.helper=",
            "-c",
            "transfer.fsckObjects=true",
            "-c",
            "gc.auto=0",
        ])
        .args(["-c", "credential.helper=cache --timeout=120"])
        .arg("-c")
        .arg(format!("credential.helper=!exec {helper}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(cmd)
}

pub(super) fn serve(
    target: &Target,
    mut caller: UnixStream,
    peer: Process,
    op: &Operation,
    input: OwnedFd,
    output: OwnedFd,
) -> io::Result<()> {
    let policy: Policy = authority::settings("/etc/keyveil/git.json")?;
    policy.authorize(op)?;
    let _ca = keyveil_core::executable::open_config(Path::new(&policy.ca_file))?;
    let (_display, guard) = target.display()?;
    let deadline = Instant::now() + LIMIT;
    let active = || {
        peer.live() && authority::connected(&caller) && guard.active() && Instant::now() < deadline
    };
    let job = Job {
        target,
        guard: &guard,
        listener: Listener::bind(Role::Git)?,
        title: format!(
            "{}\n{}",
            match op.direction {
                Direction::Fetch => "Fetch",
                Direction::Push => "Push",
            },
            op.url
        ),
    };
    // systemd owns the lifetime of the instance directory and cache.
    let directory = env::var_os("RUNTIME_DIRECTORY").ok_or(DENIED)?;
    let dir = Path::new(&directory);
    if dir.parent() != Some(Role::Git.directory().as_path()) {
        return Err(DENIED.into());
    }
    let repository = dir.join("repository");
    let mut clone = command(dir, &op.url, &policy.ca_file)?;
    clone
        .args([
            "clone",
            "--quiet",
            "--bare",
            "--no-local",
            "--no-recurse-submodules",
            "--",
            &op.url,
        ])
        .arg(&repository);
    // Git can use an intermediate launcher. The loss of either endpoint
    // during authentication also invalidates the operation.
    let connected = || {
        [&input, &output].into_iter().all(|fd| {
            authority::ready(fd, rustix::event::PollFlags::empty())
                .is_ok_and(|events| events.is_empty())
        })
    };
    job.execute(clone, &|| active() && connected())?;

    let mut service = command(dir, &op.url, &policy.ca_file)?;
    match op.direction {
        Direction::Fetch => {
            service.arg("upload-pack");
        }
        Direction::Push => {
            let hooks = dir.join("hooks");
            fs::create_dir(&hooks)?;
            symlink(
                env::current_exe()?.with_file_name("keyveil-git-publish"),
                hooks.join("pre-receive"),
            )?;
            service
                .arg("-c")
                .arg(format!("core.hooksPath={}", hooks.display()))
                .arg("receive-pack");
        }
    }
    let mut output = File::from(output);
    if !active() {
        return Err(DENIED.into());
    }
    output.write_all(b"\n")?;
    service.arg(repository).stdin(input).stdout(output);
    job.execute(service, &active)?;
    wire::send(&mut caller, &Event::Exit(0))
}
