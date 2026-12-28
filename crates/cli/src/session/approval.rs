//! A direct, single-use connection from the dedicated display process.
use super::{DENIED, io};
use rustix::net::sockopt::socket_peercred;
use std::{
    io::{Read, Write},
    os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixListener, UnixStream},
    },
    thread,
    time::{Duration, Instant},
};

const BUDGET: Duration = Duration::from_secs(1);
const MAX_MESSAGE: usize = 4096;

fn address(uid: u32, pid: i32) -> io::Result<SocketAddr> {
    if pid <= 0 {
        return Err(DENIED.into());
    }
    SocketAddr::from_abstract_name(format!("keyveil-ui-{uid}-{pid}"))
}

pub(crate) fn deliver(uid: u32, launch: &keyveil_daemon::Launch) -> io::Result<UnixStream> {
    let mut socket = UnixStream::connect_addr(&address(uid, launch.terminal)?)?;
    let peer = socket_peercred(&socket)?;
    if peer.uid.as_raw() != uid || peer.pid.as_raw_nonzero().get() != launch.terminal {
        return Err(DENIED.into());
    }
    send(&mut socket, launch)?;
    Ok(socket)
}

fn send(socket: &mut UnixStream, launch: &keyveil_daemon::Launch) -> io::Result<()> {
    socket.set_write_timeout(Some(BUDGET))?;
    let message = serde_json::to_vec(launch)?;
    if message.len() > MAX_MESSAGE {
        return Err(DENIED.into());
    }
    socket.write_all(&(message.len() as u32).to_be_bytes())?;
    socket.write_all(&message)
}

pub(super) struct Listener(UnixListener);
impl Listener {
    pub fn bind() -> io::Result<Self> {
        let listener = UnixListener::bind_addr(&address(
            rustix::process::getuid().as_raw(),
            std::process::id() as i32,
        )?)?;
        listener.set_nonblocking(true)?;
        Ok(Self(listener))
    }

    pub fn receive(self, uid: u32, expected: &keyveil_daemon::Launch) -> io::Result<UnixStream> {
        let started = Instant::now();
        let (socket, _) = loop {
            match self.0.accept() {
                Ok(pair) => break pair,
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock && started.elapsed() < BUDGET =>
                {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => return Err(error),
            }
        };
        verify(socket, uid, expected, started)
    }
}

fn verify(
    mut socket: UnixStream,
    uid: u32,
    expected: &keyveil_daemon::Launch,
    started: Instant,
) -> io::Result<UnixStream> {
    if socket_peercred(&socket)?.uid.as_raw() != uid {
        return Err(DENIED.into());
    }
    socket.set_nonblocking(true)?;
    let mut length = [0; 4];
    read_until(&mut socket, &mut length, started)?;
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 || length > MAX_MESSAGE {
        return Err(DENIED.into());
    }
    let mut bytes = vec![0; length];
    read_until(&mut socket, &mut bytes, started)?;
    let actual: keyveil_daemon::Launch = serde_json::from_slice(&bytes)?;
    if actual != *expected || !active(&mut socket) {
        return Err(DENIED.into());
    }
    Ok(socket)
}

fn read_until(socket: &mut UnixStream, mut bytes: &mut [u8], started: Instant) -> io::Result<()> {
    while !bytes.is_empty() {
        if started.elapsed() >= BUDGET {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match socket.read(bytes) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(count) => bytes = &mut bytes[count..],
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

pub(super) fn active(socket: &mut UnixStream) -> bool {
    matches!(monitor(socket), Display::Active)
}

// Keep the unanswered pipe open until the terminal has sent its status
// and dropped the connection. Otherwise sudo or a UI snapshot can win the
// race and turn a cancelled plugin prompt into an unknown execution.
pub(crate) fn cancel_prompt(socket: &mut UnixStream) -> io::Result<()> {
    socket.write_all(b"C")?;
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(Some(BUDGET))?;
    if socket.read(&mut [0])? != 0 {
        return Err(DENIED.into());
    }
    Ok(())
}

pub(super) enum Display {
    Active,
    CancelledPrompt,
    Lost,
}

pub(super) fn monitor(socket: &mut UnixStream) -> Display {
    let mut byte = [0];
    match socket.read(&mut byte) {
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Display::Active,
        Ok(1) if byte == *b"C" => Display::CancelledPrompt,
        _ => Display::Lost,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch() -> keyveil_daemon::Launch {
        keyveil_daemon::Launch {
            id: "fixture".into(),
            digest: [7; 32],
            deadline_ms: 42,
            cache: true,
            generation: 3,
            presenter: 1,
            terminal: std::process::id() as i32,
            sid: 2,
        }
    }

    #[test]
    fn direct_approval_matches_every_field_and_stays_connected() {
        let uid = rustix::process::getuid().as_raw();
        let expected = launch();
        let listener = Listener::bind().unwrap();
        let ui = deliver(uid, &expected).unwrap();
        let _duplicate = deliver(uid, &expected).unwrap();
        let mut accepted = listener.receive(uid, &expected).unwrap();
        assert!(active(&mut accepted));
        ui.shutdown(std::net::Shutdown::Both).unwrap();
        assert!(!active(&mut accepted));
    }

    #[test]
    fn another_uid_cannot_submit_or_receive_a_grant() {
        let uid = rustix::process::getuid().as_raw();
        let expected = launch();
        let (mut ui, terminal) = UnixStream::pair().unwrap();
        send(&mut ui, &expected).unwrap();
        assert!(verify(terminal, uid.wrapping_add(1), &expected, Instant::now()).is_err());
        let impostor =
            UnixListener::bind_addr(&address(uid.wrapping_add(1), expected.terminal).unwrap())
                .unwrap();
        assert!(deliver(uid.wrapping_add(1), &expected).is_err());
        drop(impostor);
    }

    #[test]
    fn every_launch_field_and_the_display_connection_are_required() {
        let uid = rustix::process::getuid().as_raw();
        for field in 0..10 {
            let expected = launch();
            let mut other = expected.clone();
            match field {
                0 => other.id.push('x'),
                1 => other.digest[0] ^= 1,
                2 => other.deadline_ms += 1,
                3 => other.cache = !other.cache,
                4 => other.generation += 1,
                5 => other.presenter += 1,
                6 => other.sid += 1,
                7 => other.terminal += 1,
                _ => (),
            }
            let (mut ui, terminal) = UnixStream::pair().unwrap();
            send(&mut ui, &other).unwrap();
            if field == 8 {
                ui.shutdown(std::net::Shutdown::Both).unwrap();
            } else if field == 9 {
                ui.write_all(b"extra").unwrap();
            }
            assert!(
                verify(terminal, uid, &expected, Instant::now()).is_err(),
                "field {field}"
            );
        }
    }

    #[test]
    fn partial_and_oversized_messages_cannot_extend_the_budget() {
        let expected = launch();
        let uid = rustix::process::getuid().as_raw();
        let (mut ui, terminal) = UnixStream::pair().unwrap();
        ui.write_all(&((MAX_MESSAGE + 1) as u32).to_be_bytes())
            .unwrap();
        assert!(verify(terminal, uid, &expected, Instant::now()).is_err());
        let (mut ui, terminal) = UnixStream::pair().unwrap();
        ui.write_all(&[0, 0]).unwrap();
        let started = Instant::now();
        assert!(verify(terminal, uid, &expected, Instant::now()).is_err());
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn the_approved_display_learns_only_the_spawned_child_pid() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut grant = super::super::grant::Grant::open(file.path()).unwrap();
        grant.claim().unwrap();
        let (mut service, _caller) = UnixStream::pair().unwrap();
        service.set_nonblocking(true).unwrap();
        let (mut display, mut ui) = UnixStream::pair().unwrap();
        display.set_nonblocking(true).unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        super::super::wait_for_sudo(
            &mut service,
            &grant,
            &mut child,
            Instant::now(),
            &mut display,
            crate::now_ms() + 5_000,
        )
        .unwrap();
        drop(display);
        let mut bytes = Vec::new();
        ui.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, pid.to_be_bytes());
    }

    #[test]
    fn the_prompt_stays_alive_until_the_terminal_has_reported_cancellation() {
        let (mut display, mut terminal) = UnixStream::pair().unwrap();
        display.set_nonblocking(true).unwrap();
        let task = thread::spawn(move || cancel_prompt(&mut display));
        terminal.set_read_timeout(Some(BUDGET)).unwrap();
        assert!(matches!(monitor(&mut terminal), Display::CancelledPrompt));
        assert!(!task.is_finished());
        drop(terminal);
        task.join().unwrap().unwrap();
    }

    #[test]
    fn display_loss_and_expiry_stop_an_unprivileged_child() {
        const CHILD: &str = "KEYVEIL_TEST_APPROVAL_CHILD";
        if std::env::var_os(CHILD).is_some() {
            thread::sleep(Duration::from_secs(30));
            return;
        }
        for (expire, cancelled) in [(false, false), (true, false), (false, true)] {
            let file = tempfile::NamedTempFile::new().unwrap();
            let mut grant = super::super::grant::Grant::open(file.path()).unwrap();
            grant.claim().unwrap();
            let (mut service, mut caller) = UnixStream::pair().unwrap();
            service.set_nonblocking(true).unwrap();
            let (mut display, mut ui) = UnixStream::pair().unwrap();
            display.set_nonblocking(true).unwrap();
            if cancelled {
                ui.write_all(b"C").unwrap();
            } else if !expire {
                ui.shutdown(std::net::Shutdown::Both).unwrap();
            }
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "session::approval::tests::display_loss_and_expiry_stop_an_unprivileged_child",
                ])
                .env(CHILD, "1")
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let deadline = if expire { 0 } else { crate::now_ms() + 30_000 };
            let result = super::super::wait_for_sudo(
                &mut service,
                &grant,
                &mut child,
                Instant::now(),
                &mut display,
                deadline,
            );
            assert!(result.is_err());
            assert!(!child.wait().unwrap().success());
            drop(service);
            let mut bytes = Vec::new();
            caller.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes.ends_with(&super::super::CANCELLED_PROMPT), cancelled);
        }
    }
}
