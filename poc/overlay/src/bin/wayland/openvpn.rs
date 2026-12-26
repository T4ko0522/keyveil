//! OpenVPN static challenge with real AskPass in an isolated network.
use super::*;
use keyveil_daemon::{Client, Command as Request, Event, State, StatusClient};
use keyveil_daemon_poc::fixture::Session;
use std::io::Write;
use std::os::unix::net::UnixListener;
#[path = "../../../../openvpn.rs"]
mod vpn_reply;
use vpn_reply::challenge_reply;

pub(super) fn exercise(
    root: &Path,
    wayland: &Path,
    askpass: &Path,
    run: impl Fn(&Path) -> Command,
) {
    fs::set_permissions(root.join("keyveil"), fs::Permissions::from_mode(0o700)).unwrap();
    let daemon = fs::canonicalize(env::args_os().nth(3).expect("keyveild binary")).unwrap();
    assert_ne!(
        fs::read_link("/proc/self/ns/net").unwrap(),
        Path::new(&env::var_os("HOST_NET").expect("HOST_NET"))
    );
    assert_eq!(
        fs::read_to_string("/proc/net/route")
            .unwrap()
            .lines()
            .count(),
        1
    );
    let openvpn = fs::canonicalize(env::args_os().nth(4).expect("openvpn binary")).unwrap();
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
    for mode in ["cancel", "lock", "answer"] {
        let management_path = root.join(format!("management-{mode}"));
        let listener = UnixListener::bind(&management_path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut vpn = Process(
            run(&openvpn)
                .args([
                    "--client",
                    "--dev",
                    "null",
                    "--remote",
                    "127.0.0.1",
                    "1194",
                    "--proto",
                    "tcp-client",
                    "--ca",
                    "/ca.crt",
                    "--auth-user-pass",
                    "--auth-nocache",
                    "--management",
                ])
                .arg(&management_path)
                .args([
                    "unix",
                    "--management-client",
                    "--management-query-passwords",
                    "--static-challenge",
                    "Fixture response",
                    "0",
                ])
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let channel = await_value(|| {
            assert!(vpn.0.try_wait().unwrap().is_none());
            listener.accept().ok().map(|(stream, _)| stream)
        });
        channel
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut channel = BufReader::new(channel);
        let prompt = (0..16)
            .find_map(|_| {
                let mut line = String::new();
                assert!(channel.read_line(&mut line).unwrap() > 0);
                line.starts_with(">PASSWORD:").then_some(line)
            })
            .unwrap();
        assert!(prompt.starts_with(">PASSWORD:Need 'Auth' username/password"));
        assert!(prompt.contains("SC:0,Fixture response"));
        let mut replies = Vec::new();
        for question in ["password", "challenge"] {
            let mut command = run(askpass);
            command
                .env("WAYLAND_DEBUG", "client")
                .env("WAYLAND_DISPLAY", wayland)
                .env("SWAYSOCK", super::socket(root, "sway-ipc."))
                .arg(if question == "password" {
                    "OpenVPN password"
                } else {
                    "Fixture response"
                })
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            for name in [
                "LD_LIBRARY_PATH",
                "KEYVEIL_FONT",
                "KEYVEIL_CODE_FONT",
                "VK_DRIVER_FILES",
            ] {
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
            super::applications::focus_field(root, wayland, &run, &input_ready);
            key(if question == "password" { 30 } else { 48 });
            match if question == "password" {
                "answer"
            } else {
                mode
            } {
                "cancel" => key(1),
                "lock" => session.lock().unwrap(),
                "answer" => key(28),
                _ => unreachable!(),
            }
            let status = await_value(|| ui.0.try_wait().unwrap());
            reader.join().unwrap();
            let mut answer = Vec::new();
            std::io::Read::read_to_end(&mut ui.0.stdout.take().unwrap(), &mut answer).unwrap();
            if question == "password" || mode == "answer" {
                assert!(status.success());
                assert_eq!(
                    answer,
                    if question == "password" {
                        b"a\n"
                    } else {
                        b"b\n"
                    }
                );
                replies.push(Some(answer));
            } else {
                assert!(!status.success());
                assert!(answer.is_empty());
                replies.push(None);
            }
            idle();
        }
        let encoded = challenge_reply(replies[0].as_deref(), replies[1].as_deref());
        assert_eq!(encoded.is_some(), mode == "answer");
        if let Some(encoded) = encoded {
            assert_eq!(encoded, "SCRV1:YQ==:Yg==");
            for (kind, value) in [("username", "fixture"), ("password", encoded.as_str())] {
                writeln!(channel.get_mut(), "{kind} \"Auth\" \"{value}\"").unwrap();
                let success = (0..16)
                    .find_map(|_| {
                        let mut line = String::new();
                        assert!(channel.read_line(&mut line).unwrap() > 0);
                        line.starts_with("SUCCESS:").then_some(line)
                    })
                    .unwrap();
                assert!(success.contains(kind) && success.contains("entered"));
            }
        }
        drop(channel);
        await_value(|| vpn.0.try_wait().unwrap());
        println!("KEYVEIL_APPLICATION openvpn challenge {mode}=ok");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn challenge_requires_both_ui_responses() {
        assert_eq!(
            super::challenge_reply(Some(b"a\n"), Some(b"b\n")),
            Some("SCRV1:YQ==:Yg==".into())
        );
        assert_eq!(super::challenge_reply(Some(b"a\n"), None), None);
        assert_eq!(super::challenge_reply(None, Some(b"b\n")), None);
        assert_eq!(super::challenge_reply(None, None), None);
    }
}
