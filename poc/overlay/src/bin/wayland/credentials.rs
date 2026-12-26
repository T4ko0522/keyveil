//! Only the disposable compositor and mock logind receive events.
use super::*;
use keyveil_daemon::{State, StatusClient};
use keyveil_daemon_poc::fixture::Session;

pub(super) fn exercise(
    root: &Path,
    wayland: &Path,
    program: &Path,
    daemon: &Path,
    mode: &str,
    run: impl Fn(&Path) -> Command,
) {
    fs::set_permissions(root.join("keyveil"), fs::Permissions::from_mode(0o700)).unwrap();
    let session = Session::start(root).unwrap();
    let mut service = run(daemon);
    session.configure(&mut service, root);
    let _daemon = Process(service.spawn().unwrap());
    let socket = root.join("keyveil/daemon.sock");
    let idle = || {
        await_value(|| {
            let status = StatusClient::connect(&socket, false).ok()?.read().ok()?;
            (status.state == State::Idle).then_some(())
        });
    };
    idle();
    let mut command = run(program);
    command
        .env("WAYLAND_DISPLAY", wayland)
        .env("SWAYSOCK", super::socket(root, "sway-ipc."))
        .env("KEYVEIL_ISOLATED_RUNTIME", root);
    for key in [
        "LD_LIBRARY_PATH",
        "KEYVEIL_FONT",
        "KEYVEIL_CODE_FONT",
        "KEYVEIL_GCR_LIBRARY",
        "KEYVEIL_KEYRING_DAEMON",
        "KEYVEIL_KEYRING_UI_CASE",
    ] {
        if let Some(value) = env::var_os(key) {
            command.env(key, value);
        }
    }
    if mode == "--credentials" {
        let test = env::args().nth(4).expect("exact Rust test name");
        let mut probe = Process(
            command
                .args([
                    "--ignored",
                    "--exact",
                    &test,
                    "--nocapture",
                    "--test-threads=1",
                ])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut key = None;
        let mut device = None;
        let mut completed = false;
        let ipc = super::socket(root, "sway-ipc.");
        let client = |program: &Path| {
            let mut client = run(program);
            client.env("SWAYSOCK", &ipc).env("WAYLAND_DISPLAY", wayland);
            client
        };
        for line in BufReader::new(probe.0.stdout.take().unwrap()).lines() {
            let line = line.unwrap();
            // A lease can become active long before the new panel has painted.
            // Observe the close control on the isolated output before sending input.
            if test.starts_with("product_") && line.starts_with("FIXTURE ") {
                await_value(|| {
                    capture(&client, |pixels| {
                        pixels
                            .as_chunks::<3>()
                            .0
                            .iter()
                            .take(1280 * 60)
                            .any(|rgb| rgb[0] > 215 && rgb[1] < 130 && rgb[2] < 145)
                            .then_some(())
                    })
                });
            }
            match line.as_str() {
                "FIXTURE keyring-allow" | "FIXTURE keyring-deny" => {
                    device.get_or_insert_with(|| pointer(wayland));
                    let x = output_x(&client)
                        + if line == "FIXTURE keyring-allow" {
                            830
                        } else {
                            740
                        };
                    let status = client(Path::new("swaymsg"))
                        .arg(format!("seat seat0 cursor set {x} 55; seat seat0 cursor press button1; seat seat0 cursor release button1"))
                        .status()
                        .unwrap();
                    assert!(status.success(), "private pointer IPC failed");
                }
                "FIXTURE masked"
                | "FIXTURE echo"
                | "FIXTURE repeat"
                | "FIXTURE keyring-partial"
                | "FIXTURE keyring-fresh" => {
                    let key = key.get_or_insert_with(|| keyboard_input(root, wayland));
                    // Let the UI worker apply the new question before requesting focus.
                    thread::sleep(Duration::from_millis(150));
                    let focus_started = Instant::now();
                    focus_request(&socket);
                    if test.starts_with("product_") {
                        // A Focused reply acknowledges the daemon request. The
                        // private UI still needs to apply focus and present it.
                        await_value(|| {
                            capture(&client, |pixels| {
                                let focused = pixels
                                    .as_chunks::<3>()
                                    .0
                                    .iter()
                                    .take(1280 * 200)
                                    .filter(|rgb| **rgb == [0x36, 0x36, 0x36])
                                    .count();
                                (focused > 1000).then_some(())
                            })
                        });
                        println!(
                            "KEYVEIL_KEYRING_FOCUS_READY:{}ms",
                            focus_started.elapsed().as_millis()
                        );
                    } else {
                        thread::sleep(Duration::from_millis(500));
                    }
                    key(
                        if matches!(line.as_str(), "FIXTURE echo" | "FIXTURE keyring-fresh") {
                            48
                        } else {
                            30
                        },
                    );
                    if line == "FIXTURE keyring-partial" {
                        session.lock().unwrap();
                    } else {
                        key(28);
                        if line == "FIXTURE repeat" {
                            // A mismatch must not deliver anything to GCR.
                            key(48);
                            key(28);
                            key(30);
                            key(28);
                            key(30);
                            key(28);
                        }
                    }
                }
                "FIXTURE lock" => session.lock().unwrap(),
                "FIXTURE keyring-lock" => {
                    let mut status = StatusClient::connect(&socket, true).unwrap();
                    let current = status.read().unwrap();
                    assert_eq!(current.state, State::Active);
                    assert_eq!(current.kind, Some(keyveil_daemon::Kind::Notification));
                    let connection = status.shutdown_handle().unwrap();
                    session.lock().unwrap();
                    loop {
                        connection
                            .set_read_timeout(Some(Duration::from_secs(5)))
                            .unwrap();
                        match status.read().unwrap().state {
                            State::Locked | State::Revoked => break,
                            State::Active => (),
                            State::Idle => panic!("keyring display ended before lock revocation"),
                        }
                    }
                    fs::write(root.join("keyring-lock-observed"), b"revoked").unwrap();
                }
                _ => {
                    completed |=
                        line.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored;");
                    println!("{line}");
                }
            }
        }
        assert!(
            probe.0.wait().unwrap().success() && completed,
            "failed {test}"
        );
    } else {
        pinentry(root, wayland, &socket, &session, command);
    }
    idle();
}

fn focus_request(socket: &Path) {
    use keyveil_daemon::{Client, Command as Request, Event};
    assert_eq!(
        Client::connect(socket)
            .unwrap()
            .send(&Request::Focus)
            .unwrap(),
        Event::Focused
    );
}

fn keyboard_input(root: &Path, wayland: &Path) -> impl Fn(u32) {
    let (conn, kb) = keyboard::keyboard(wayland, root);
    let start = Instant::now();
    move |code| {
        let time = start.elapsed().as_millis() as u32;
        kb.key(time, code, 1);
        kb.key(time + 1, code, 0);
        conn.roundtrip().unwrap();
        thread::sleep(Duration::from_millis(80));
    }
}

fn pinentry(root: &Path, wayland: &Path, socket: &Path, session: &Session, mut command: Command) {
    use std::{io::Write, sync::mpsc};
    let key = keyboard_input(root, wayland);
    let mut agent = Process(
        command
            .env("WAYLAND_DEBUG", "client")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut input = agent.0.stdin.take().unwrap();
    let responses = agent.0.stdout.take().unwrap();
    let events = agent.0.stderr.take().unwrap();
    let (send, recv) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(responses).lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let (send, frames) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(events).lines().map_while(Result::ok) {
            if line.contains("set_keyboard_interactivity(2)") {
                let _ = send.send("on-demand");
            } else if line.contains("wl_keyboard") && line.contains(".enter(") {
                let _ = send.send("enter");
            }
        }
    });
    let timeout = Duration::from_secs(15);
    let expect = |expected: &str| {
        assert_eq!(
            recv.recv_timeout(timeout)
                .unwrap_or_else(|err| panic!("waiting for {expected}: {err}")),
            expected
        )
    };
    let focus = || {
        let until = Instant::now() + timeout;
        let wait = |name| loop {
            if frames
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|err| panic!("waiting for {name}: {err}"))
                == name
            {
                break;
            }
        };
        wait("on-demand");
        wait("on-demand");
        focus_request(socket);
        wait("enter");
        thread::sleep(Duration::from_millis(500));
    };
    expect("OK ready");
    writeln!(input, "SETREPEAT Again\nGETPIN").unwrap();
    expect("OK");
    focus();
    // Mismatch, then type a matching pair without clicking either field.
    for code in [30, 28, 48, 28, 30, 28, 30, 28] {
        key(code);
    }
    expect("S PIN_REPEATED");
    expect("D a");
    expect("OK");
    println!("repeat passed");
    writeln!(input, "GETPIN").unwrap();
    focus();
    key(48);
    session.lock().unwrap();
    expect("ERR 83886179 canceled");
    println!("lock passed");
    writeln!(input, "RESET\nGETPIN").unwrap();
    expect("OK");
    focus();
    key(46);
    key(28);
    expect("D c");
    expect("OK");
    writeln!(input, "BYE").unwrap();
    expect("OK");
    assert!(await_value(|| agent.0.try_wait().unwrap()).success());
    println!("pinentry repeat, lock and fresh request passed");
}
