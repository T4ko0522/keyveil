//! The service accepts fixed-size frames. It never accepts a role, owner or clock from a frame.
use crate::{FRAME, PRIVATE, PUBLIC, write_message};
use keyveil_broker_poc::{Broker, Peer, Role};
use rustix::{
    event::{PollFd, PollFlags, poll},
    net::sockopt::socket_peercred,
};
use std::{
    fs,
    io::{self, Read},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    time::Instant,
};

struct Connection {
    peer: Peer,
    stream: UnixStream,
    frame: [u8; FRAME],
    used: usize,
}

impl Connection {
    fn receive(&mut self, broker: &mut Broker) -> io::Result<()> {
        let n = self.stream.read(&mut self.frame[self.used..])?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.used += n;
        if self.used == FRAME {
            self.used = 0;
            let action = serde_json::from_slice(&self.frame)?;
            let reply = broker.handle(self.peer, action, Instant::now());
            write_message(&self.stream, reply)?;
        }
        Ok(())
    }
}

fn listen(path: &str, mode: u32) -> io::Result<UnixListener> {
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    Ok(listener)
}

fn identity(stream: &UnixStream, private: bool) -> io::Result<Role> {
    match (private, socket_peercred(stream)?.uid.as_raw()) {
        (false, 1100) => Ok(Role::User),
        (true, 1301) => Ok(Role::Ui),
        (true, 1302) => Ok(Role::Executor),
        (true, 1303) => Ok(Role::Adapter),
        (true, 1304) => Ok(Role::Session),
        _ => Err(io::ErrorKind::PermissionDenied.into()),
    }
}

pub fn run() -> io::Result<()> {
    let private = listen(PRIVATE, 0o660)?;
    let public = listen(PUBLIC, 0o666)?;
    let mut broker = Broker::default();
    let mut serial = 0_u64;
    let mut clients: Vec<Connection> = Vec::new();
    println!("P17_BROKER");
    loop {
        let mut fds = vec![
            PollFd::new(&private, PollFlags::IN),
            PollFd::new(&public, PollFlags::IN),
        ];
        fds.extend(
            clients
                .iter()
                .map(|c| PollFd::new(&c.stream, PollFlags::IN | PollFlags::RDHUP)),
        );
        poll(&mut fds, None)?;
        let mut events: Vec<_> = fds.iter().map(PollFd::revents).collect();
        // Observe all closures before dispatch, even if a receiver is also ready.
        let gone = PollFlags::ERR | PollFlags::HUP | PollFlags::RDHUP | PollFlags::NVAL;
        for (client, event) in clients.iter().zip(&events[2..]) {
            if event.intersects(gone) {
                broker.disconnect(client.peer);
            }
        }
        // Apply the trusted session state before any simultaneous consumption.
        for monitor in [true, false] {
            for (client, event) in clients.iter_mut().zip(&mut events[2..]) {
                if (client.peer.0 == Role::Session) == monitor
                    && !event.intersects(gone)
                    && event.contains(PollFlags::IN)
                    && client.receive(&mut broker).is_err()
                {
                    broker.disconnect(client.peer);
                    *event = PollFlags::ERR;
                }
            }
        }
        let mut ready = events[2..].iter();
        clients.retain(|_| !ready.next().unwrap().intersects(gone));
        for (index, listener) in [&private, &public].iter().enumerate() {
            if !events[index].contains(PollFlags::IN) {
                continue;
            }
            let (stream, _) = listener.accept()?;
            let Ok(role) = identity(&stream, index == 0) else {
                continue;
            };
            // Reserve space for protected services even if public clients idle.
            if clients.len() >= 16
                || (role == Role::User
                    && clients.iter().filter(|c| c.peer.0 == Role::User).count() >= 4)
            {
                continue;
            }
            stream.set_nonblocking(true)?;
            serial = serial.checked_add(1).ok_or(io::ErrorKind::InvalidData)?;
            clients.push(Connection {
                peer: Peer(role, serial),
                stream,
                frame: [0; FRAME],
                used: 0,
            });
        }
    }
}
