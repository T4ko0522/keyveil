//! Actual systemd user requests. All key events go to a private compositor.
use super::*;
use std::os::unix::net::UnixDatagram;

pub(super) fn exercise(
    root: &Path,
    socket: &Path,
    mut agent: Command,
    client: impl Fn(&Path) -> Command,
    desktop: impl Desktop,
) {
    let session = focus::Fixture::start(root, &agent, &client, false);
    let (connection, keyboard) = keyboard(socket, root);
    let mut agent = Process(agent.arg("--user").stderr(Stdio::piped()).spawn().unwrap());
    let errors = agent.0.stderr.take().unwrap();
    let warnings = thread::spawn(move || {
        BufReader::new(errors)
            .lines()
            .map_while(Result::ok)
            .any(|line| line.contains("rune: still quitting"))
    });
    let directory = root.join("systemd/ask-password");
    await_value(|| directory.is_dir().then_some(()));
    let started = Instant::now();
    let key = |code| {
        let now = started.elapsed().as_millis() as u32;
        keyboard.key(now, code, 1);
        keyboard.key(now + 1, code, 0);
        connection.roundtrip().unwrap();
        thread::sleep(Duration::from_millis(80));
    };
    let frame = || askpass_frame(&client, &desktop);
    for action in [
        "silent", "masked", "echo", "escape", "other", "lock", "next",
    ] {
        let echo = match action {
            "silent" => "--echo=no",
            "echo" => "--echo=yes",
            _ => "--echo=masked",
        };
        let mut query = Process(
            client(Path::new("systemd-ask-password"))
                .args(["--no-tty", "--user", "--timeout=20", echo, "Fixture"])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        await_value(|| {
            assert!(agent.0.try_wait().unwrap().is_none(), "agent stopped");
            assert!(query.0.try_wait().unwrap().is_none(), "no user request");
            (frame().1 > 30).then_some(())
        });
        desktop.move_to(460, FIELD_Y);
        thread::sleep(Duration::from_millis(80));
        desktop.click();
        thread::sleep(Duration::from_millis(300));
        let before = frame().0;
        for _ in 0..5 {
            key(30);
        }
        if action == "silent" {
            assert_eq!(frame().0, before, "visible feedback in silent mode");
        } else {
            await_value(|| (frame().0 > before + 20).then_some(()));
        }
        let expected = match action {
            "escape" => {
                key(1);
                None
            }
            "lock" => {
                session.revoke();
                None
            }
            "other" => {
                let request = fs::read_dir(&directory)
                    .unwrap()
                    .flatten()
                    .find(|e| e.file_name().as_encoded_bytes().starts_with(b"ask."))
                    .unwrap();
                let text = fs::read_to_string(request.path()).unwrap();
                let target = text
                    .lines()
                    .find_map(|l| l.strip_prefix("Socket="))
                    .unwrap();
                assert_eq!(Path::new(target).parent(), Some(directory.as_path()));
                UnixDatagram::unbound()
                    .unwrap()
                    .send_to(b"+other", target)
                    .unwrap();
                Some(b"other\n".as_slice())
            }
            _ => {
                key(28);
                Some(b"aaaaa\n".as_slice())
            }
        };
        let status = await_value(|| query.0.try_wait().unwrap());
        let mut output = Vec::new();
        query
            .0
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut output)
            .unwrap();
        assert_eq!(status.success(), expected.is_some(), "{action}");
        assert!(
            output == expected.unwrap_or_default(),
            "unexpected answer: {action}"
        );
        session.verify_return(&client);
        await_value(|| (frame().1 == 0).then_some(()));
        println!("systemd {action} passed");
    }
    agent.0.kill().unwrap();
    agent.0.wait().unwrap();
    assert!(
        !warnings.join().unwrap(),
        "a dialog's quit watcher survived its request"
    );
}
