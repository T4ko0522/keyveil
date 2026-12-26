//! Disposable KeePassXC database, real AskPass and private display lease.
use super::*;
use keyveil_daemon::{Client, Command as Request, Event, State, StatusClient};
use keyveil_daemon_poc::fixture::Session;
use std::io::Write;

pub(super) fn exercise(
    root: &Path,
    wayland: &Path,
    askpass: &Path,
    run: impl Fn(&Path) -> Command,
) {
    fs::set_permissions(root.join("keyveil"), fs::Permissions::from_mode(0o700)).unwrap();
    let daemon = fs::canonicalize(env::args_os().nth(3).expect("keyveild binary")).unwrap();
    let keepass = fs::canonicalize(env::args_os().nth(4).expect("keepassxc-cli binary")).unwrap();
    let database = root.join("fixture.kdbx");
    let database_command = |args: &[&str], input: &[u8]| {
        let mut child = Process(
            run(&keepass)
                .args(args)
                .arg(&database)
                .env("QT_QPA_PLATFORM", "offscreen")
                .stdin(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        child.0.stdin.take().unwrap().write_all(input).unwrap();
        await_value(|| child.0.try_wait().unwrap()).success()
    };
    assert!(database_command(&["db-create", "-p"], b"a\na\n"));
    let session = Session::start(root).unwrap();
    let mut daemon_command = run(&daemon);
    session.configure(&mut daemon_command, root);
    let _daemon = Process(daemon_command.spawn().unwrap());
    let socket = root.join("keyveil/daemon.sock");
    let idle = || {
        await_value(|| {
            let state = StatusClient::connect(&socket, false)
                .ok()?
                .read()
                .ok()?
                .state;
            (state == State::Idle).then_some(())
        })
    };
    idle();
    let (_pointer_connection, _pointer_device) = pointer(wayland);
    let (connection, keyboard) = keyboard::keyboard(wayland, root);
    let start = Instant::now();
    let key = |code| {
        let time = start.elapsed().as_millis() as u32;
        keyboard.key(time, code, 1);
        keyboard.key(time + 1, code, 0);
        connection.roundtrip().unwrap();
        thread::sleep(Duration::from_millis(100));
    };
    for mode in ["cancel", "lock", "unlock"] {
        let mut command = run(askpass);
        command
            .env("WAYLAND_DEBUG", "client")
            .env("WAYLAND_DISPLAY", wayland)
            .env("SWAYSOCK", super::socket(root, "sway-ipc."))
            .arg("KeePassXC fixture database password")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in ["LD_LIBRARY_PATH", "KEYVEIL_FONT", "KEYVEIL_CODE_FONT"] {
            if let Some(value) = env::var_os(name) {
                command.env(name, value);
            }
        }
        let mut ui = Process(command.spawn().unwrap());
        let input_ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ready = input_ready.clone();
        let stderr = ui.0.stderr.take().unwrap();
        let reader = thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if line.contains("wl_keyboard") && line.contains(".enter(") {
                    ready.store(true, std::sync::atomic::Ordering::Release);
                }
            }
        });
        await_value(|| {
            assert!(ui.0.try_wait().unwrap().is_none());
            let state = StatusClient::connect(&socket, false)
                .ok()?
                .read()
                .ok()?
                .state;
            (state == State::Active).then_some(())
        });
        thread::sleep(Duration::from_millis(500));
        assert_eq!(
            Client::connect(&socket)
                .unwrap()
                .send(&Request::Focus)
                .unwrap(),
            Event::Focused
        );
        thread::sleep(Duration::from_millis(500));
        focus_field(root, wayland, &run, &input_ready);
        key(30);
        match mode {
            "cancel" => key(1),
            "lock" => session.lock().unwrap(),
            "unlock" => key(28),
            _ => unreachable!(),
        }
        let status = await_value(|| ui.0.try_wait().unwrap());
        reader.join().unwrap();
        let mut answer = Vec::new();
        std::io::Read::read_to_end(&mut ui.0.stdout.take().unwrap(), &mut answer).unwrap();
        if mode == "unlock" {
            assert!(status.success());
            assert_eq!(answer, b"a\n");
            assert!(database_command(&["db-info"], &answer));
        } else {
            assert!(!status.success());
            assert!(answer.is_empty());
            assert!(!database_command(&["db-info"], &answer));
        }
        idle();
        println!("KEYVEIL_APPLICATION keepassxc {mode}=ok");
    }
}

pub(super) fn focus_field(
    root: &Path,
    wayland: &Path,
    run: &impl Fn(&Path) -> Command,
    input_ready: &std::sync::atomic::AtomicBool,
) {
    let client = |name: &Path| {
        let mut command = run(name);
        command
            .env("WAYLAND_DISPLAY", wayland)
            .env("SWAYSOCK", super::socket(root, "sway-ipc."));
        command
    };
    let x = output_x(&client) + 500;
    for request in [
        "focus output HEADLESS-1".to_owned(),
        format!("seat seat0 cursor set {x} 89"),
        "seat seat0 cursor press button1".into(),
        "seat seat0 cursor release button1".into(),
    ] {
        assert!(
            client(Path::new("swaymsg"))
                .arg(request)
                .status()
                .unwrap()
                .success()
        );
    }
    await_value(|| {
        input_ready
            .load(std::sync::atomic::Ordering::Acquire)
            .then_some(())
    });
}
