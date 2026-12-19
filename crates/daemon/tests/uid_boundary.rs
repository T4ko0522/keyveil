//! Local fixtures only. No inherited daemon or desktop endpoint is used.
use keyveil_daemon::{Client, Command, Event, Kind, Manager};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixListener},
    process::{Child, Command as Process},
    time::{Duration, Instant},
};

struct Fixture {
    root: std::path::PathBuf,
    child: Option<Child>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn same_uid_endpoint_is_accepted_without_executable_identity() {
    let root = std::env::temp_dir().join(format!("keyveil-uid-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let mut fixture = Fixture { root, child: None };
    fs::set_permissions(&fixture.root, fs::Permissions::from_mode(0o700)).unwrap();
    let socket = fixture.root.join("fixture.sock");
    fixture.child = Some(
        Process::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "fixture_endpoint", "--nocapture"])
            .env("KEYVEIL_UID_FIXTURE_SOCKET", &socket)
            .spawn()
            .unwrap(),
    );
    let started = Instant::now();
    while !fixture.root.join("ready").exists() {
        assert!(started.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut client = Client::connect(&socket).unwrap();
    assert_eq!(client.send(&Command::Poll).unwrap(), Event::Idle);
    assert!(fixture.child.as_mut().unwrap().wait().unwrap().success());
}

#[test]
#[ignore = "spawned only by the endpoint test"]
fn fixture_endpoint() {
    let Some(socket) = std::env::var_os("KEYVEIL_UID_FIXTURE_SOCKET") else {
        return;
    };
    let listener = UnixListener::bind(socket).unwrap();
    fs::write(
        listener
            .local_addr()
            .unwrap()
            .as_pathname()
            .unwrap()
            .with_file_name("ready"),
        b"ready",
    )
    .unwrap();
    let (mut stream, _) = listener.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).unwrap();
    assert!(matches!(
        serde_json::from_str::<Command>(&line).unwrap(),
        Command::Poll
    ));
    writeln!(stream, "{}", serde_json::to_string(&Event::Idle).unwrap()).unwrap();
}

#[test]
fn knowing_a_request_id_does_not_allow_another_connection_to_finish_it() {
    for kind in [Kind::Notification, Kind::Interaction, Kind::AgentSudo] {
        let mut manager = Manager::default();
        assert_eq!(
            manager.command(
                1,
                Command::Request {
                    id: "owned".into(),
                    kind,
                    deadline_ms: 10,
                },
                0
            ),
            Event::Granted { id: "owned".into() }
        );
        for command in [
            Command::Cancel { id: "owned".into() },
            Command::Release { id: "owned".into() },
            Command::FinishInteraction { id: "owned".into() },
        ] {
            let expected = if matches!(command, Command::Cancel { .. }) {
                Event::Idle
            } else {
                Event::Rejected
            };
            assert_eq!(manager.command(2, command, 1), expected);
            assert_eq!(
                manager.command(1, Command::Poll, 1),
                Event::Granted { id: "owned".into() }
            );
        }
        assert_eq!(
            manager.command(1, Command::Release { id: "owned".into() }, 1),
            Event::Idle
        );
    }
}
