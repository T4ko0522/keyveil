//! An operation's listener is only a rendezvous. The peer must also be
//! a direct child of the OpenSSH process started for this request.
use super::{
    Child, Target,
    authority::{self, Process},
    channel::Listener,
    render::Renderer,
};
use keyveil_credentials::managed::{
    DENIED, Event, LIMIT, Progress, Role, dialog,
    ssh::{Operation, Policy},
    wire,
};
use rustix::termios::{Winsize, tcgetwinsize};
use std::{
    env,
    io::{self, Write},
    os::{
        fd::OwnedFd,
        unix::{net::UnixStream, process::ExitStatusExt},
    },
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const HOME: &str = "/var/lib/keyveil-ssh";
const AGENT: &str = "/run/keyveil-ssh/agent.sock";

// The desktop foreground process group gets SIGWINCH. OpenSSH runs in
// another session, but reads its window size from this same input terminal.
struct Terminal {
    input: OwnedFd,
    size: Winsize,
}

impl Terminal {
    fn watch(op: &Operation, input: &OwnedFd) -> io::Result<Option<Self>> {
        if matches!(
            op,
            Operation::Connect {
                tty: None | Some(true),
                ..
            }
        ) && let Ok(size) = tcgetwinsize(input)
        {
            return Ok(Some(Self {
                input: input.try_clone()?,
                size,
            }));
        }
        Ok(None)
    }

    fn resized(&mut self) -> bool {
        let Ok(size) = tcgetwinsize(&self.input) else {
            return false;
        };
        std::mem::replace(&mut self.size, size) != size
    }
}

fn identity(key: &str) -> PathBuf {
    Path::new(HOME).join("keys").join(key)
}

fn command(op: &Operation, input: Stdio, output: Stdio) -> io::Result<(Command, String)> {
    let policy: Policy = authority::settings("/etc/keyveil/ssh.json")?;
    policy.authorize(op)?;
    let askpass = env::current_exe()?.with_file_name("keyveil-ssh-askpass");
    let (mut program, label) = match op {
        Operation::Connect { name, tty, .. } => {
            let dest = policy.destinations.get(name).ok_or(DENIED)?;
            let helper = askpass
                .to_str()
                .filter(|s| {
                    s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"/_-.+".contains(&c))
                })
                .ok_or(DENIED)?;
            let mut ssh =
                Command::new(option_env!("KEYVEIL_SSH_PROGRAM").unwrap_or("/usr/bin/ssh"));
            ssh.args([
                "-F",
                "/dev/null",
                "-oStrictHostKeyChecking=yes",
                "-oGlobalKnownHostsFile=/dev/null",
                "-oUserKnownHostsFile=/var/lib/keyveil-ssh/known_hosts",
                "-oUpdateHostKeys=no",
                "-oClearAllForwardings=yes",
                "-oForwardAgent=no",
                "-oIdentitiesOnly=yes",
                "-oEscapeChar=none",
                "-oPermitLocalCommand=yes",
            ])
            .arg(format!("-oLocalCommand=exec {helper} --keyveil-connected"));
            if let Some(tty) = tty {
                ssh.arg(if *tty { "-t" } else { "-T" });
            }
            if let Some(key) = &dest.identity {
                ssh.arg("-i").arg(identity(key));
            } else {
                ssh.arg("-oPubkeyAuthentication=no");
            }
            ssh.args([
                "-p",
                &dest.port.to_string(),
                "-l",
                &dest.user,
                "--",
                &dest.host,
            ])
            .stdin(input);
            (ssh, format!("{}@{}:{}", dest.user, dest.host, dest.port))
        }
        Operation::Sign { key } | Operation::Public { key } => {
            let mut cmd = Command::new(
                option_env!("KEYVEIL_SSH_KEYGEN_PROGRAM").unwrap_or("/usr/bin/ssh-keygen"),
            );
            let label = if matches!(op, Operation::Sign { .. }) {
                cmd.args(["-Y", "sign", "-n", "git"]).stdin(input);
                format!("Git · {key}")
            } else {
                cmd.arg("-y").stdin(Stdio::null());
                key.clone()
            };
            cmd.arg("-f").arg(identity(key));
            (cmd, label)
        }
        Operation::Add { key } | Operation::Remove { key } | Operation::Test { key } => {
            let mut cmd =
                Command::new(option_env!("KEYVEIL_SSH_ADD_PROGRAM").unwrap_or("/usr/bin/ssh-add"));
            match op {
                Operation::Add { .. } => cmd.arg(identity(key)),
                Operation::Test { .. } => {
                    cmd.arg("-T").arg(identity(key).with_added_extension("pub"))
                }
                _ => cmd.arg("-d").arg(identity(key).with_added_extension("pub")),
            };
            cmd.stdin(Stdio::null());
            (cmd, format!("ssh-add · {key}"))
        }
    };
    program
        .env_clear()
        .env("SSH_AUTH_SOCK", AGENT)
        .env("HOME", HOME)
        .env("SHELL", "/bin/sh")
        .env("DISPLAY", ":keyveil")
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("SSH_ASKPASS", askpass)
        .env(dialog::OWNER, process::id().to_string())
        .env("TERM", "xterm-256color")
        .current_dir(HOME)
        .stdout(output)
        .stderr(Stdio::null());
    Ok((program, label))
}

pub(super) fn serve(
    target: &Target,
    mut caller: UnixStream,
    peer: Process,
    op: &Operation,
    input: OwnedFd,
    output: OwnedFd,
) -> io::Result<()> {
    let agent = Process::service("keyveil-ssh-agent.service")?;
    let mut terminal = Terminal::watch(op, &input)?;
    let (mut program, label) = command(op, input.into(), output.into())?;
    let deadline = Instant::now() + LIMIT;
    let display = target.display()?;
    let mut listener = Some(Listener::bind(Role::Ssh)?);
    let connected = || peer.live() && authority::connected(&caller);
    if !display.1.revalidate() || !connected() || !agent.live() {
        return Err(DENIED.into());
    }
    let mut display = Some(display);
    let mut child = Child(program.spawn()?);
    let issuer = Process::new(child.0.id())?;
    let mut ui = None::<(Renderer, UnixStream, Process)>;
    let mut replies = caller.try_clone()?;
    loop {
        if !connected() {
            return Err(DENIED.into());
        }
        let current = || {
            display.as_ref().is_some_and(|(_, guard)| guard.active())
                && agent.live()
                && Instant::now() < deadline
        };
        let authorize = || {
            display
                .as_ref()
                .is_some_and(|(_, guard)| guard.revalidate())
                && current()
                && connected()
        };
        if listener.is_some() && !current() {
            return Err(DENIED.into());
        }
        if let Some(exit) = child.0.try_wait()? {
            if matches!(op, Operation::Connect { .. }) && listener.is_some() && exit.success() {
                return Err(DENIED.into());
            }
            let code = exit
                .code()
                .unwrap_or_else(|| 128 + exit.signal().unwrap_or(1)) as u8;
            return wire::send(&mut caller, &Event::Exit(code));
        }
        let Some(channel) = &listener else {
            // No further credential requests are possible once authenticated.
            if terminal.as_mut().is_some_and(Terminal::resized) {
                issuer.notify_resize();
            }
            thread::sleep(Duration::from_millis(100));
            continue;
        };
        if let Some((panel, sock, adapter)) = ui.as_mut() {
            let valid = || {
                adapter.matches(sock)
                    && issuer.issued(sock).unwrap_or(false)
                    && authority::connected(sock)
            };
            if !valid()
                || panel
                    .tick(authorize, || current() && connected() && valid())?
                    .is_some()
            {
                ui.take();
            }
        }
        if ui.is_none()
            && let Some((mut sock, adapter, kind)) = channel.next(&issuer)?
        {
            if !authorize() {
                return Err(DENIED.into());
            }
            match kind {
                b'P' => {
                    let (_, guard) = display.as_ref().ok_or(DENIED)?;
                    ui = Some((
                        Renderer::for_operation(target, guard, &sock, &label)?,
                        sock,
                        adapter,
                    ));
                }
                b'T' if matches!(op, Operation::Connect { .. } | Operation::Sign { .. }) => {
                    wire::send(&mut replies, &Event::Status(Progress::Touch))?;
                    sock.write_all(b"Y")?;
                }
                b'C' if matches!(op, Operation::Connect { .. }) => {
                    listener.take();
                    display.take();
                    wire::send(&mut replies, &Event::Status(Progress::Connected))?;
                    sock.write_all(b"Y")?;
                }
                _ => return Err(DENIED.into()),
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn interactive_connections_track_terminal_size_changes() {
    use rustix::termios::tcsetwinsize;
    use std::fs::File;

    let input: OwnedFd = File::options()
        .read(true)
        .write(true)
        .open("/dev/ptmx")
        .unwrap()
        .into();
    let connect = |tty| Operation::Connect {
        name: "work".into(),
        user: None,
        port: None,
        tty,
    };
    let mut size = Winsize {
        ws_row: 24,
        ws_col: 80,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    for tty in [None, Some(true)] {
        tcsetwinsize(&input, size).unwrap();
        let mut terminal = Terminal::watch(&connect(tty), &input).unwrap().unwrap();
        assert!(!terminal.resized());
        size.ws_col += 20;
        tcsetwinsize(&input, size).unwrap();
        assert!(terminal.resized());
        assert!(!terminal.resized());
    }
    assert!(
        Terminal::watch(&connect(Some(false)), &input)
            .unwrap()
            .is_none()
    );
    let sign = Operation::Sign { key: "main".into() };
    assert!(Terminal::watch(&sign, &input).unwrap().is_none());
    let (pipe, _writer) = io::pipe().unwrap();
    assert!(
        Terminal::watch(&connect(None), &pipe.into())
            .unwrap()
            .is_none()
    );
}
