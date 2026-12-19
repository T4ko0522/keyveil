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
mod focus;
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

pub(super) fn exercise(
    root: &Path,
    socket: &Path,
    mut askpass: Command,
    client: impl Fn(&Path) -> Command,
    msg: impl Fn(&str),
    trace: click::Trace,
) {
    if env::args().nth(3).as_deref() == Some("--clipboard") {
        return clipboard::exercise(root, socket, askpass, client, msg);
    }
    let (conn, kb) = keyboard(socket, root);
    let owner =
        match env::args().nth(3).as_deref() {
            None => {
                let (tx, server) = lease(root);
                Lease::Mock(tx, server)
            }
            Some(mode @ ("--focus" | "--sleep" | "--crash")) => Lease::Daemon(
                focus::Fixture::start(root, &askpass, &client, mode == "--sleep"),
            ),
            _ => panic!("expected --focus, --sleep or --crash"),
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
    let layout = || {
        let out = client(Path::new("swaymsg"))
            .args(["-rt", "get_inputs"])
            .stdout(Stdio::piped())
            .output()
            .unwrap();
        let inputs: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        inputs
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["type"] == "keyboard")
            .unwrap()["xkb_active_layout_name"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let frame = || {
        capture(&client, |pixels| {
            let crop = |top: usize, bottom: usize| {
                pixels
                    .as_chunks::<3>()
                    .0
                    .as_chunks::<1280>()
                    .0
                    .iter()
                    .take(bottom)
                    .skip(top)
                    .flat_map(|row| row[358..680].iter().copied())
                    .collect::<Vec<_>>()
            };
            let input = crop(170, 205).iter().filter(|p| p[0] > 170).count();
            let label = crop(222, 249);
            let lit = label.iter().filter(|p| p[0] > 160).count();
            let orange = label
                .iter()
                .filter(|p| p[0] > 180 && p[1] < 170 && p[2] < 140)
                .count();
            (input, lit, orange)
        })
    };
    let first = await_value(|| {
        assert!(
            dialog.0.try_wait().unwrap().is_none(),
            "AskPass exited before input"
        );
        let n = frame();
        (n.1 > 30).then_some(n)
    });
    let initial_layout = layout();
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
            let x = output_x(&client) + 862;
            msg(&format!("seat seat0 cursor set {x} 20"));
            thread::sleep(Duration::from_millis(120));
            msg("seat seat0 cursor press button1");
            msg("seat seat0 cursor release button1");
            msg("seat seat0 cursor set 50 500");
            await_value(|| (frame().1 < 10).then_some(()));
            check_background();
            live.focus(&client);
            await_value(|| events.try_iter().any(|e| e == "enter").then_some(()));
            println!("background_after_collapse=true refocus=true");
        }
    } else {
        let x = output_x(&client) + 460;
        msg(&format!("seat seat0 cursor set {x} 188"));
        msg("seat seat0 cursor press button1");
        msg("seat seat0 cursor release button1");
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
    await_value(|| {
        let f = frame();
        (f.0 > first.0 + 20 && f.1 > 30 && f.1.abs_diff(first.1) > 10).then_some(())
    });
    assert_ne!(layout(), initial_layout);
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
