use super::*;
use keyveil_daemon::Kind;
use std::thread;

// Pre-grant the test connection without creating a real sudo permit or unit.
fn granted(kind: Kind, lifetime_ms: u64) -> (BufReader<UnixStream>, Arc<Mutex<Manager>>) {
    let (client, server) = UnixStream::pair().unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let manager = Arc::new(Mutex::new(Manager::default()));
    manager.lock().unwrap().command(
        1,
        Command::Request {
            id: "active".into(),
            kind,
            deadline_ms: now() + lifetime_ms,
        },
        now(),
    );
    let state = manager.clone();
    thread::spawn(move || {
        let _ = serve(server, state.clone(), 1, Arc::default());
        state.lock().unwrap().disconnect(1);
    });
    let mut reader = BufReader::new(client);
    assert!(matches!(poll(&mut reader), Ok(Event::Granted { .. })));
    (reader, manager)
}

fn poll(reader: &mut BufReader<UnixStream>) -> io::Result<Event> {
    serde_json::to_writer(reader.get_mut(), &Command::Poll)?;
    reader.get_mut().write_all(b"\n")?;
    Ok(serde_json::from_slice(&read_frame(reader)?)?)
}

fn assert_closed(mut reader: BufReader<UnixStream>) {
    assert_eq!(
        read_frame(&mut reader).unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );
}

#[test]
fn active_sudo_survives_a_pause_between_frames_without_consuming_focus() {
    let (mut reader, state) = granted(Kind::AgentSudo, 10_000);
    let (mut remote, _) = granted(Kind::SshSudo, 10_000);
    state.lock().unwrap().command(2, Command::Focus, now());
    thread::sleep(Duration::from_millis(1400));
    assert_eq!(
        poll(&mut reader).unwrap(),
        Event::Focus {
            id: "active".into()
        }
    );
    assert!(matches!(poll(&mut reader), Ok(Event::Granted { .. })));
    assert!(matches!(poll(&mut remote), Ok(Event::Granted { .. })));
}

#[test]
fn lock_or_expiry_closes_an_idle_sudo_even_without_another_poll() {
    let (locked, state) = granted(Kind::AgentSudo, 10_000);
    let (expired, _) = granted(Kind::AgentSudo, 500);
    state.lock().unwrap().set_locked(true);
    assert_closed(locked);
    assert_closed(expired);
}

#[test]
fn a_partial_frame_or_an_unrelated_request_gets_no_extra_wait() {
    let (mut partial, _) = granted(Kind::AgentSudo, 10_000);
    partial.get_mut().write_all(b"{").unwrap();
    let (notification, _) = granted(Kind::Notification, 10_000);
    let (interaction, _) = granted(Kind::Interaction, 10_000);
    assert_closed(partial);
    assert_closed(notification);
    assert_closed(interaction);
}

#[test]
fn even_a_valid_sudo_cannot_hold_an_idle_connection_indefinitely() {
    let (reader, _) = granted(Kind::AgentSudo, 60_000);
    reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    assert_closed(reader);
}
