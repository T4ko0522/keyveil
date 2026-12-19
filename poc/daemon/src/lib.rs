//! These probes never contact an authentication service or a physical key.
pub mod fixture;
#[cfg(test)]
mod tests {
    use keyveil_daemon::{Command, Event, Kind, Manager, TouchEvent, WaitingFile, confirms_touch};
    #[test]
    fn temporary_waiting_file_does_not_prove_touch() {
        let path = std::env::temp_dir().join(format!("keyveil-wait-poc-{}", std::process::id()));
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        drop(file);
        let watch = WaitingFile::watch(&path).unwrap();
        let open = std::fs::File::open(&path).unwrap();
        assert_eq!(watch.drain().unwrap(), vec![TouchEvent::Waiting]);
        drop(open);
        let events = watch.drain().unwrap();
        assert_eq!(events, vec![TouchEvent::Ended]);
        assert!(!confirms_touch(&events[0], "operation-a"));
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn temporary_socket_client_roundtrip() {
        use std::{
            io::{BufRead, BufReader, Write},
            os::unix::net::UnixListener,
        };
        let path =
            std::env::temp_dir().join(format!("keyveil-ipc-poc-{}.sock", std::process::id()));
        let listener = UnixListener::bind(&path).unwrap();
        let thread = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            assert_eq!(line.trim(), r#""Poll""#);
            stream.write_all(b"\"Idle\"\n").unwrap();
        });
        let mut client = keyveil_daemon::Client::connect(&path).unwrap();
        assert_eq!(client.send(&Command::Poll).unwrap(), Event::Idle);
        thread.join().unwrap();
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn mock_session_cancels_without_replay() {
        let mut manager = Manager::default();
        let command = Command::Request {
            id: "session".into(),
            kind: Kind::Interaction,
            deadline_ms: 50,
        };
        assert_eq!(
            manager.command(1, command, 0),
            Event::Granted {
                id: "session".into()
            }
        );
        manager.set_locked(true);
        manager.set_locked(false);
        assert_eq!(
            manager.command(1, Command::Poll, 1),
            Event::Revoked {
                id: "session".into()
            }
        );
    }
}
