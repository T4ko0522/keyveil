//! Guest-only driver. Each relay is a separate non-privileged systemd service.
//! The driver sockets are accessible only to the test account.
use crate::{PRIVATE, PUBLIC, read_message, write_message};
use keyveil_broker_poc::{
    Action::{self, *},
    LIFETIME,
    Purpose::{self, *},
    Reply::{self, Denied, Pending, Released},
    Request,
};
use rustix::net::sockopt::socket_peercred;
use std::{
    fs, io,
    os::unix::net::UnixStream,
    thread,
    time::{Duration, Instant},
};

// In the user role verify the kernel's private socket restriction before
// making any protocol requests. No other error counts as a permissions denial.
pub fn relay(uid: u32) -> io::Result<()> {
    if uid == 1100 {
        for path in [
            PRIVATE,
            "/run/p17-ui.sock",
            "/run/p17-exec.sock",
            "/run/p17-adapter.sock",
            "/run/p17-session.sock",
        ] {
            assert_eq!(
                UnixStream::connect(path).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }
    }
    let stream = UnixStream::connect(if uid == 1100 { PUBLIC } else { PRIVATE })?;
    assert_eq!(socket_peercred(&stream)?.uid.as_raw(), 1300);
    let (mut input, mut output) = (io::stdin().lock(), io::stdout().lock());
    write_message(&mut output, (uid, std::process::id()))?;
    loop {
        let Some(action) = read_message::<Option<Action>>(&mut input)? else {
            drop(stream);
            return write_message(&mut output, Reply::Accepted);
        };
        write_message(&stream, action)?;
        let reply: Reply = read_message(&stream)?;
        write_message(&mut output, reply)?;
    }
}

struct Actor {
    stream: UnixStream,
    pid: u32,
}

impl Actor {
    fn open(role: &str, uid: u32) -> Self {
        let stream = UnixStream::connect(format!("/run/p17-{role}.sock")).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (actual, pid): (u32, u32) = read_message(&stream).unwrap();
        assert_eq!(uid, actual);
        Self { stream, pid }
    }

    fn send(&self, action: Action) -> Reply {
        write_message(&self.stream, Some(action)).unwrap();
        read_message(&self.stream).unwrap()
    }

    fn expect(&self, action: Action, expected: Reply) {
        assert_eq!(self.send(action), expected, "{action:?}");
    }

    fn begin(&self, purpose: Purpose) -> Request {
        let Pending(r) = self.send(Begin(purpose)) else {
            panic!("request rejected")
        };
        assert_eq!(r.purpose, purpose);
        r
    }

    fn close(self) {
        write_message(&self.stream, None::<Action>).unwrap();
        assert_eq!(
            read_message::<Reply>(&self.stream).unwrap(),
            Reply::Accepted
        );
    }
}

fn confirmed(user: &Actor, exec: &Actor, ui: &Actor) -> Request {
    let r = user.begin(Launch(5));
    exec.expect(Prepare(r), Reply::Accepted);
    ui.expect(Inspect, Pending(r));
    ui.expect(Confirm(r), Reply::Accepted);
    r
}

fn confirmed_input(adapter: &Actor, ui: &Actor, kind: u8) -> Request {
    let r = adapter.begin(Input(kind));
    ui.expect(Inspect, Pending(r));
    ui.expect(Confirm(r), Reply::Accepted);
    r
}

fn restart() -> io::Result<()> {
    let previous = socket_peercred(&UnixStream::connect(PUBLIC)?)?.pid;
    fs::write("/run/p17-driver/restart", [])?;
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(new) = UnixStream::connect(PUBLIC) {
            let peer = socket_peercred(&new)?;
            assert_eq!(peer.uid.as_raw(), 1300);
            if peer.pid != previous {
                return Ok(());
            }
        }
        assert!(Instant::now() < until, "no replacement broker");
        thread::sleep(Duration::from_millis(25));
    }
}

pub fn drive() -> io::Result<()> {
    let until = Instant::now() + Duration::from_secs(5);
    while UnixStream::connect(PUBLIC).is_err() {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(10));
    }
    let user = Actor::open("user", 1100);
    let other = Actor::open("user", 1100);
    assert_ne!(user.pid, other.pid);
    let session = Actor::open("session", 1304);
    let ui = Actor::open("ui", 1301);
    let exec = Actor::open("exec", 1302);
    let adapter = Actor::open("adapter", 1303);

    user.expect(Begin(Launch(5)), Denied);
    other.expect(Unlock, Denied);
    session.expect(Unlock, Reply::Accepted);
    let r = user.begin(Launch(5));
    for op in [
        Cancel(r),
        Inspect,
        Confirm(r),
        Prepare(r),
        Consume(r),
        Begin(Input(2)),
    ] {
        other.expect(op, Denied);
    }
    other.expect(Begin(Launch(6)), Denied);
    user.expect(Confirm(r), Denied);
    user.expect(Cancel(r), Reply::Accepted);
    other.expect(Begin(Input(4)), Denied);
    println!("P17_SAME_UID");

    let next = user.begin(Launch(5));
    assert_ne!(next, r);
    exec.expect(Prepare(next), Reply::Accepted);
    exec.expect(Consume(next), Denied);
    ui.expect(Confirm(next), Denied);
    ui.expect(Inspect, Pending(next));
    ui.expect(Confirm(r), Denied);
    ui.expect(Confirm(next), Reply::Accepted);
    ui.expect(Confirm(next), Denied);
    other.expect(Consume(next), Denied);
    adapter.expect(Consume(next), Denied);
    exec.expect(
        Consume(Request {
            purpose: Launch(6),
            ..next
        }),
        Denied,
    );
    exec.expect(Consume(next), Released);
    exec.expect(Consume(next), Denied);
    println!("P17_LAUNCH");

    let second = Actor::open("adapter", 1303);
    assert_ne!(adapter.pid, second.pid);
    for kind in [2, 4] {
        let input = confirmed_input(&adapter, &ui, kind);
        second.expect(Consume(input), Denied);
        user.expect(Consume(input), Denied);
        exec.expect(Consume(input), Denied);
        adapter.expect(Consume(input), Released);
        adapter.expect(Consume(input), Denied);
    }
    let locked = confirmed_input(&adapter, &ui, 2);
    session.expect(Lock, Reply::Accepted);
    session.expect(Unlock, Reply::Accepted);
    adapter.expect(Consume(locked), Denied);
    let timed_out = confirmed_input(&adapter, &ui, 4);
    thread::sleep(LIFETIME + Duration::from_millis(50));
    adapter.expect(Consume(timed_out), Denied);
    let orphan = confirmed_input(&second, &ui, 4);
    second.close();
    adapter.expect(Consume(orphan), Denied);
    // A fresh request must be possible immediately after the owning adapter exits.
    let fresh = confirmed_input(&adapter, &ui, 4);
    adapter.expect(Consume(fresh), Released);
    println!("P17_INPUT");

    let cancelled = confirmed(&user, &exec, &ui);
    user.expect(Cancel(cancelled), Reply::Accepted);
    exec.expect(Consume(cancelled), Denied);
    let locked = confirmed(&user, &exec, &ui);
    session.expect(Lock, Reply::Accepted);
    user.expect(Begin(Launch(5)), Denied);
    session.expect(Unlock, Reply::Accepted);
    exec.expect(Consume(locked), Denied);
    let expired = confirmed(&user, &exec, &ui);
    thread::sleep(LIFETIME + Duration::from_millis(50));
    exec.expect(Consume(expired), Denied);
    let withdrawn = confirmed(&other, &exec, &ui);
    other.close();
    exec.expect(Consume(withdrawn), Denied);
    let closed = confirmed(&user, &exec, &ui);
    ui.close();
    exec.expect(Consume(closed), Denied);
    let ui = Actor::open("ui", 1301);
    let abandoned = confirmed(&user, &exec, &ui);
    exec.close();
    let exec = Actor::open("exec", 1302);
    exec.expect(Consume(abandoned), Denied);
    let lost = confirmed(&user, &exec, &ui);
    session.close();
    exec.expect(Consume(lost), Denied);
    user.expect(Begin(Launch(5)), Denied);
    println!("P17_REVOKE");
    let session = Actor::open("session", 1304);
    session.expect(Unlock, Reply::Accepted);
    let old = confirmed(&user, &exec, &ui);
    restart()?;
    for actor in [user, ui, exec, adapter, session] {
        actor.close();
    }
    let (user, ui, exec, session) = (
        Actor::open("user", 1100),
        Actor::open("ui", 1301),
        Actor::open("exec", 1302),
        Actor::open("session", 1304),
    );
    user.expect(Begin(Launch(5)), Denied);
    session.expect(Unlock, Reply::Accepted);
    exec.expect(Consume(old), Denied);
    let fresh = confirmed(&user, &exec, &ui);
    assert_ne!(fresh, old);
    exec.expect(Consume(old), Denied);
    exec.expect(Consume(fresh), Released);
    for actor in [user, ui, exec, session] {
        actor.close();
    }
    println!("P17_RESTART");
    println!("P17_DONE");
    Ok(())
}
