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
    io::copy(&mut io::stdin(), &mut io::sink())?;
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

pub(super) fn probe(root: &Path, config: &Path, marker: &Path, socket: &Path) -> io::Result<()> {
    let detector = UnixListener::bind(root.join("yubikey-touch-detector.socket"))?;
    detector.set_nonblocking(true)?;
    let helper = UnixListener::bind(root.join("helper.sock"))?;
    helper.set_nonblocking(true)?;
    fs::write(
        config,
        format!(
            "[logging]\nlevel='off'\n[touch]\nopenpgp_detector=true\nwaiting_file='{}'\n",
            marker.display()
        ),
    )?;
    assert_eq!(
        Client::connect(socket)?.send(&Request::Reload)?,
        Event::Reloaded
    );
    let mut stream = accept(&detector)?;
    stream.write_all(b"U2F_1")?;
    thread::sleep(Duration::from_millis(300));
    assert!(helper.accept().is_err());
    stream.write_all(b"GPG_1")?;
    let mut notification = accept(&helper)?;
    wait(&mut notification, b"gpg!!")?;
    let held = fs::File::open(marker)?;
    let mut other = accept(&helper)?;
    wait(&mut other, b"plain")?;
    stream.write_all(b"GPG_0")?;
    wait(&mut notification, b"stop")?;
    other.set_read_timeout(Some(Duration::from_millis(200)))?;
    let mut byte = [0];
    use std::io::Read;
    assert!(other.read(&mut byte).is_err());
    drop(held);
    wait(&mut other, b"stop")?;
    stream.write_all(b"GPG_1")?;
    let mut notification = accept(&helper)?;
    wait(&mut notification, b"gpg!!")?;
    drop(stream);
    wait(&mut notification, b"stop")?;
    let mut stream = accept(&detector)?;
    stream.write_all(b"GPG_1")?;
    let mut notification = accept(&helper)?;
    wait(&mut notification, b"gpg!!")?;
    fs::write(
        config,
        format!(
            "[logging]\nlevel='off'\n[touch]\nwaiting_file='{}'\n",
            marker.display()
        ),
    )?;
    assert_eq!(
        Client::connect(socket)?.send(&Request::Reload)?,
        Event::Reloaded
    );
    wait(&mut notification, b"stop")?;
    println!("openpgp_start_stop_disconnect_reload_and_u2f_filter=true");
    Ok(())
}

fn accept(listener: &UnixListener) -> io::Result<UnixStream> {
    let start = Instant::now();
    loop {
        match listener.accept() {
            Ok((stream, _)) => return Ok(stream),
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock
                    && start.elapsed() < Duration::from_secs(8) =>
            {
                thread::sleep(Duration::from_millis(25))
            }
            Err(e) => return Err(e),
        }
    }
}
