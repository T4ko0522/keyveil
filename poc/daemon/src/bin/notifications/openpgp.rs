use super::*;
use std::os::unix::net::{UnixListener, UnixStream};

pub(super) fn helper() -> io::Result<()> {
    let root = PathBuf::from(env::var_os("HOME").ok_or(io::ErrorKind::NotFound)?);
    let mut signal = UnixStream::connect(root.join("helper.sock"))?;
    let kind = if env::args().skip(1).collect::<Vec<_>>() == ["notify", "--openpgp"] {
        b"gpg!!"
    } else {
        b"plain"
    };
    signal.write_all(kind)?;
    let bytes = io::copy(&mut io::stdin(), &mut io::sink())?;
    if kind == b"gpg!!" {
        assert_eq!(bytes, 0, "a detector hint must never confirm completion");
    }
    signal.write_all(b"stop")
}

fn wait(stream: &mut UnixStream, expected: &[u8]) -> io::Result<()> {
    use std::io::Read;
    stream.set_read_timeout(Some(Duration::from_secs(8)))?;
    let mut bytes = vec![0; expected.len()];
    stream.read_exact(&mut bytes)?;
    assert_eq!(bytes, expected);
    Ok(())
}

fn quiet(stream: &mut UnixStream) -> io::Result<()> {
    use std::io::Read;
    stream.set_read_timeout(Some(Duration::from_millis(200)))?;
    let mut byte = [0];
    assert!(
        matches!(stream.read(&mut byte), Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut))
    );
    Ok(())
}

fn no_notification(helper: &UnixListener) -> io::Result<()> {
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(250) {
        match helper.accept() {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => (),
            Err(error) => return Err(error),
            Ok(_) => panic!("unexpected notification from an unsupported hint"),
        }
        thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

fn watch_event(watcher: &mut Client, expected: Event) -> io::Result<()> {
    let started = Instant::now();
    loop {
        let event = watcher.send(&Request::WatchOpenPgp)?;
        if event == expected {
            return Ok(());
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "expected {expected:?}, got {event:?}"
        );
        thread::sleep(Duration::from_millis(25));
    }
}

fn unsupported_hints(
    stream: &mut UnixStream,
    helper: &UnixListener,
    mut watcher: Option<&mut Client>,
) -> io::Result<()> {
    for ends in [b"U2F_0MAC_0", b"MAC_0U2F_0"] {
        for frames in [b"U2F_1MAC_1", ends] {
            stream.write_all(frames)?;
            no_notification(helper)?;
            if let Some(watcher) = &mut watcher {
                assert_eq!(watcher.send(&Request::WatchOpenPgp)?, Event::Idle);
            }
        }
    }
    Ok(())
}

pub(super) fn probe(
    root: &Path,
    config: &Path,
    marker: &Path,
    socket: &Path,
    session: &zbus::blocking::Connection,
) -> io::Result<()> {
    let detector = UnixListener::bind(root.join("yubikey-touch-detector.socket"))?;
    detector.set_nonblocking(true)?;
    let helper = UnixListener::bind(root.join("helper.sock"))?;
    helper.set_nonblocking(true)?;
    let configure = |enabled: bool| -> io::Result<()> {
        fs::write(
            config,
            format!(
                "[logging]\nlevel='off'\n[touch]\nopenpgp_detector={enabled}\nwaiting_file='{}'\n",
                marker.display()
            ),
        )?;
        assert_eq!(
            Client::connect(socket)?.send(&Request::Reload)?,
            Event::Reloaded
        );
        Ok(())
    };
    configure(true)?;
    let mut stream = accept(&detector)?;
    unsupported_hints(&mut stream, &helper, None)?;
    stream.write_all(b"U2F_1MAC_1GPG_1")?;
    let mut notification = accept(&helper)?;
    wait(&mut notification, b"gpg!!")?;
    let held = fs::File::open(marker)?;
    let mut other = accept(&helper)?;
    wait(&mut other, b"plain")?;
    stream.write_all(b"MAC_0U2F_0")?;
    quiet(&mut notification)?;
    stream.write_all(b"GPG_0U2F_1MAC_1")?;
    wait(&mut notification, b"stop")?;
    quiet(&mut other)?;
    no_notification(&helper)?;
    drop(held);
    wait(&mut other, b"stop")?;
    stream.write_all(b"GPG_1")?;
    let mut notification = accept(&helper)?;
    wait(&mut notification, b"gpg!!")?;
    stream.write_all(b"MAC_0U2F_0GPG_")?;
    drop(stream);
    wait(&mut notification, b"stop")?;
    let mut stream = accept(&detector)?;
    stream.write_all(b"GPG_1")?;
    let mut notification = accept(&helper)?;
    wait(&mut notification, b"gpg!!")?;
    configure(false)?;
    wait(&mut notification, b"stop")?;
    println!("openpgp_start_stop_partial_disconnect_reload_and_unsupported_hint_filter=true");

    configure(true)?;
    watch_probe(&detector, &helper, socket, session)
}

fn watch_probe(
    detector: &UnixListener,
    helper: &UnixListener,
    socket: &Path,
    session: &zbus::blocking::Connection,
) -> io::Result<()> {
    let mut stream = accept(detector)?;
    let mut watcher = Client::connect(socket)?;
    assert_eq!(watcher.send(&Request::WatchOpenPgp)?, Event::Idle);
    unsupported_hints(&mut stream, helper, Some(&mut watcher))?;
    stream.write_all(b"U2F_1MAC_1GPG_1")?;
    watch_event(&mut watcher, Event::OpenPgpWaiting)?;
    stream.write_all(b"MAC_0U2F_0")?;
    no_notification(helper)?;
    assert_eq!(watcher.send(&Request::WatchOpenPgp)?, Event::OpenPgpWaiting);
    stream.write_all(b"GPG_0U2F_1MAC_1")?;
    watch_event(&mut watcher, Event::Idle)?;
    no_notification(helper)?;
    stream.write_all(b"GPG_1GPG_")?;
    watch_event(&mut watcher, Event::OpenPgpWaiting)?;
    drop(stream);
    watch_event(&mut watcher, Event::Idle)?;
    // The subscription expires after one second, as long as the retry delay.
    let mut stream = accept_while(detector, || {
        assert_eq!(watcher.send(&Request::WatchOpenPgp)?, Event::Idle);
        Ok(())
    })?;
    stream.write_all(b"GPG_1")?;
    watch_event(&mut watcher, Event::OpenPgpWaiting)?;
    session
        .emit_signal(
            None::<&str>,
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
            "PrepareForSleep",
            &(true,),
        )
        .map_err(io::Error::other)?;
    watch_event(&mut watcher, Event::Rejected)?;
    no_notification(helper)?;
    session
        .emit_signal(
            None::<&str>,
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
            "PrepareForSleep",
            &(false,),
        )
        .map_err(io::Error::other)?;
    let started = Instant::now();
    while StatusClient::connect(socket, false)?.read()?.state != State::Idle {
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(25));
    }
    let mut watcher = Client::connect(socket)?;
    assert_eq!(watcher.send(&Request::WatchOpenPgp)?, Event::Idle);
    stream.write_all(b"U2F_1MAC_1GPG_1")?;
    no_notification(helper)?;
    assert_eq!(watcher.send(&Request::WatchOpenPgp)?, Event::Idle);
    stream.write_all(b"MAC_0U2F_0GPG_0GPG_1")?;
    watch_event(&mut watcher, Event::OpenPgpWaiting)?;
    stream.write_all(b"GPG_0")?;
    watch_event(&mut watcher, Event::Idle)?;
    no_notification(helper)?;
    println!(
        "openpgp_watch_ignores_unsupported_hints=true partial_disconnect_clears_watch=true reconnect_restores_watch=true sleep_revokes_and_suppresses_stale_wait=true"
    );
    Ok(())
}

fn accept(listener: &UnixListener) -> io::Result<UnixStream> {
    accept_while(listener, || Ok(()))
}

fn accept_while(
    listener: &UnixListener,
    mut poll: impl FnMut() -> io::Result<()>,
) -> io::Result<UnixStream> {
    let start = Instant::now();
    loop {
        match listener.accept() {
            Ok((stream, _)) => return Ok(stream),
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock
                    && start.elapsed() < Duration::from_secs(8) =>
            {
                poll()?;
                thread::sleep(Duration::from_millis(25))
            }
            Err(e) => return Err(e),
        }
    }
}
