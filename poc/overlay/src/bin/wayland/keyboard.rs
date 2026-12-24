//! Only the test compositor and the standalone AskPass process receive input.
use super::*;
use keyveil_daemon::{Command as Request, Event, Kind, read_frame};
use std::{
    io::{Read, Write},
    os::{fd::AsFd, unix::net::UnixListener},
    sync::mpsc,
};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as Manager,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Keyboard,
};
wayland_client::delegate_noop!(Seat: ignore WlSeat);
wayland_client::delegate_noop!(Seat: ignore Manager);
wayland_client::delegate_noop!(Seat: ignore Keyboard);

pub(super) fn keyboard(socket: &Path, root: &Path) -> (Connection, Keyboard) {
    let conn =
        Connection::from_socket(std::os::unix::net::UnixStream::connect(socket).unwrap()).unwrap();
    let (globals, queue) = registry_queue_init::<Seat>(&conn).unwrap();
    let q = queue.handle();
    let seat: WlSeat = globals.bind(&q, 1..=5, ()).unwrap();
    let manager: Manager = globals.bind(&q, 1..=1, ()).unwrap();
    let device = manager.create_virtual_keyboard(&seat, &q, ());
    let keymap = Command::new("xkbcli")
        .args(["compile-keymap", "--layout", "us,de"])
        .output()
        .unwrap();
    assert!(keymap.status.success());
    let mut bytes = keymap.stdout;
    bytes.push(0);
    let path = root.join("keymap");
    fs::write(&path, &bytes).unwrap();
    let map = fs::File::open(path).unwrap();
    device.keymap(1, map.as_fd(), bytes.len() as u32);
    conn.roundtrip().unwrap();
    (conn, device)
}

#[path = "clipboard.rs"]
mod clipboard;
#[path = "focus.rs"]
pub(super) mod focus;
#[path = "password.rs"]
mod password;
enum Lease {
    Mock(mpsc::Sender<()>, thread::JoinHandle<()>),
    Daemon(focus::Fixture),
}
fn lease(root: &Path) -> (mpsc::Sender<()>, thread::JoinHandle<()>) {
    let listener = UnixListener::bind(root.join("keyveil/daemon.sock")).unwrap();
    let (tx, rx) = mpsc::channel();
    let task = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut peer = BufReader::new(stream);
        let next = |peer: &mut BufReader<_>| {
            serde_json::from_slice::<Request>(&read_frame(peer).unwrap()).unwrap()
        };
        let Request::Request {
            id,
            kind: Kind::Interaction,
            ..
        } = next(&mut peer)
        else {
            panic!("missing interaction")
        };
        let mut revoked = false;
        loop {
            let reply = if rx.try_recv().is_ok() {
                revoked = true;
                Event::Revoked { id: id.clone() }
            } else {
                Event::Granted { id: id.clone() }
            };
            writeln!(peer.get_mut(), "{}", serde_json::to_string(&reply).unwrap()).unwrap();
            match next(&mut peer) {
                Request::Poll if !revoked => (),
                Request::Release { id: owner } if revoked && owner == id => {
                    writeln!(peer.get_mut(), "\"Idle\"").unwrap();
                    break;
                }
                _ => panic!("unexpected lease transition"),
            }
        }
    });
    (tx, task)
}

pub(super) trait Desktop {
    fn output(&self) -> &str;
    fn move_to(&self, x: i64, y: i64);
    fn click(&self);
    fn layout(&self) -> String;
    fn switch_layout(&self) {}
}

// Default theme, one line of description, no separate Pinentry caption.
// The layout is in the header. The prompt disappears when the panel collapses.
const FIELD_Y: i64 = 89;
fn askpass_frame(
    client: &impl Fn(&Path) -> Command,
    desktop: &impl Desktop,
) -> (usize, usize, usize) {
    capture_output(client, desktop.output(), |pixels| {
        let rows = pixels.as_chunks::<3>().0.as_chunks::<1280>().0;
        let input = rows[72..108]
            .iter()
            .flat_map(|r| &r[358..680])
            .filter(|p| p[0] > 170)
            .count();
        let prompt = rows[44..65]
            .iter()
            .flat_map(|r| &r[350..470])
            .any(|p| p[0] > 170);
        let label = rows[6..35].iter().flat_map(|r| &r[640..840]);
        let lit = if prompt {
            label.clone().filter(|p| p[0] > 160).count()
        } else {
            0
        };
        let orange = label
            .filter(|p| p[0] > 180 && p[1] < 170 && p[2] < 140)
            .count();
        (input, lit, orange)
    })
}

pub(super) fn exercise(
    root: &Path,
    socket: &Path,
    mut askpass: Command,
    client: impl Fn(&Path) -> Command,
    desktop: impl Desktop,
    trace: click::Trace,
) {
    if env::args().nth(3).as_deref() == Some("--systemd") {
        return password::exercise(root, socket, askpass, client, desktop);
    }
    if matches!(
        env::args().nth(3).as_deref(),
        Some("--clipboard" | "--stationary")
    ) {
        return clipboard::exercise(root, socket, askpass, client, desktop, trace);
    }
    let (conn, kb) = keyboard(socket, root);
    let owner =
        match env::args().nth(3).as_deref() {
            None | Some("--click") => {
                let (tx, server) = lease(root);
                Lease::Mock(tx, server)
            }
            Some(mode @ ("--focus" | "--sleep" | "--crash")) => Lease::Daemon(
                focus::Fixture::start(root, &askpass, &client, mode == "--sleep"),
            ),
            _ => panic!("unknown AskPass probe mode"),
        };
    let mut dialog = Process(
        askpass
            .arg("Fixture")
            .env("WAYLAND_DEBUG", "client")
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let err = dialog.0.stderr.take().unwrap();
    let (event, events) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(err).lines().map_while(Result::ok) {
            if line.contains("set_keyboard_interactivity(2)") {
                let _ = event.send("on-demand");
            } else if line.contains("set_keyboard_interactivity(1)") {
                let _ = event.send("exclusive");
            } else if line.contains("wl_keyboard") && line.contains(".enter(") {
                let _ = event.send("enter");
            }
        }
    });
    let frame = || askpass_frame(&client, &desktop);
    let first = await_value(|| {
        assert!(
            dialog.0.try_wait().unwrap().is_none(),
            "AskPass exited before input"
        );
        let n = frame();
        (n.1 > 30).then_some(n)
    });
    let initial_layout = desktop.layout();
    let check_background = || {
        let before = trace.background_keys();
        kb.key(100, 42, 1);
        kb.key(101, 42, 0);
        conn.roundtrip().unwrap();
        await_value(|| (trace.background_keys() >= before + 2).then_some(()));
    };
    if let Lease::Daemon(live) = &owner {
        // Wait for the initial surface creation and post-presentation key policy.
        let next = || events.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(next(), "on-demand");
        assert_eq!(next(), "on-demand");
        check_background();
        live.focus(&client);
        assert_eq!(next(), "exclusive");
        assert_eq!(next(), "enter");
        println!("focus_requested=true keyboard_enter_before_click=true");
        if env::args().nth(3).as_deref() == Some("--crash") {
            dialog.0.kill().unwrap();
            dialog.0.wait().unwrap();
            live.verify_return(&client);
            check_background();
            println!("background_after_crash=true");
            return;
        }
        if env::args().nth(3).as_deref() == Some("--focus") {
            desktop.move_to(862, 20);
            thread::sleep(Duration::from_millis(120));
            desktop.click();
            desktop.move_to(50, 500);
            await_value(|| (frame().1 < 10).then_some(()));
            check_background();
            println!("background_after_collapse=true");
            desktop.move_to(640, 20);
            await_value(|| (frame().1 > 30).then_some(()));
            check_background();
            desktop.move_to(50, 500);
            await_value(|| (frame().1 < 10).then_some(()));
            println!("hover_keeps_background=true");
            live.focus(&client);
            await_value(|| events.try_iter().any(|e| e == "enter").then_some(()));
            println!("refocus=true");
        }
    } else {
        desktop.move_to(460, FIELD_Y);
        desktop.click();
        await_value(|| events.try_iter().any(|e| e == "enter").then_some(()));
    }
    thread::sleep(Duration::from_millis(200));
    for i in 0..5 {
        kb.key(10 * i, 30, 1);
        kb.key(10 * i + 1, 30, 0);
    }
    conn.roundtrip().unwrap();
    await_value(|| (frame().0 > first.0 + 20).then_some(()));
    kb.modifiers(0, 0, 2, 0);
    conn.roundtrip().unwrap();
    await_value(|| (frame().2 > 40).then_some(()));
    kb.modifiers(0, 0, 0, 0);
    conn.roundtrip().unwrap();
    await_value(|| (frame().2 == 0).then_some(()));
    kb.modifiers(0, 0, 0, 1);
    conn.roundtrip().unwrap();
    desktop.switch_layout();
    await_value(|| {
        let f = frame();
        (f.0 > first.0 + 20 && f.1 > 30 && f.1.abs_diff(first.1) > 10).then_some(())
    });
    assert_ne!(desktop.layout(), initial_layout);
    match &owner {
        Lease::Daemon(live) => live.revoke(),
        Lease::Mock(tx, _) => tx.send(()).unwrap(),
    }
    let status = await_value(|| dialog.0.try_wait().unwrap());
    assert_eq!(status.code(), Some(1));
    let mut bytes = Vec::new();
    dialog
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    assert!(bytes.is_empty());
    check_background();
    match owner {
        Lease::Mock(_, server) => server.join().unwrap(),
        Lease::Daemon(live) => live.verify_return(&client),
    }
    println!(
        "input_pixels_changed=true caps_on_off=true layout_changed=true revoked=true stdout_empty=true"
    );
}
