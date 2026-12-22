use super::*;
use std::os::unix::net::{UnixListener, UnixStream};

fn subscription(socket: &UnixListener) -> io::Result<UnixStream> {
    let mut stream = wait("bar subscription", || match socket.accept() {
        Ok((stream, _)) => Ok(Some(stream)),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
        Err(e) => Err(e),
    })?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut line = String::new();
    BufReader::new(&mut stream).read_line(&mut line)?;
    ensure(
        "watch request",
        matches!(
            serde_json::from_str(&line)?,
            Request::Status { watch: true }
        ),
    )?;
    Ok(stream)
}

pub(super) fn probe(
    root: &Path,
    address: &str,
    display: &Path,
    cli: &Path,
    waybar: &Path,
    qs: &Path,
    grim: &Path,
) -> io::Result<()> {
    let listener = UnixListener::bind(root.join("keyveil/daemon.sock"))?;
    listener.set_nonblocking(true)?;
    std::os::unix::fs::symlink(cli, root.join("bin/keyveil"))?;
    fs::write(
        root.join("config.json"),
        include_str!("../../../../../integrations/waybar/config.json"),
    )?;
    fs::write(
        root.join("shell.qml"),
        include_str!("../../../../../integrations/quickshell/shell.qml"),
    )?;
    fs::write(
        root.join("style.css"),
        "window { background: black; color: white; }",
    )?;
    let screen = || capture(grim, root, address, display);
    let baseline = screen()?;
    for (binary, args) in [
        (waybar, &["-c", "config.json", "-s", "style.css"][..]),
        (qs, &["-p", "shell.qml"][..]),
    ] {
        let bar = Compositor(Process(
            command(binary, root, address, Some(display))
                .args(args)
                .env("QT_QUICK_BACKEND", "software")
                .env("QT_QPA_PLATFORM", "wayland")
                .env("GDK_BACKEND", "wayland")
                .stderr(Stdio::inherit())
                .process_group(0)
                .spawn()?,
        ));
        let mut stream = subscription(&listener)?;
        let idle = r#"{"state":"idle","kind":null,"queued":0,"elapsed_ms":0}"#;
        writeln!(stream, "{idle}")?;
        thread::sleep(Duration::from_millis(500));
        let initial = screen()?;
        ensure("initial bar", initial != baseline)?;
        let active = r#"{"state":"active","kind":"Interaction","queued":2,"elapsed_ms":3000}"#;
        writeln!(stream, "{active}")?;
        wait("active bar", || {
            let image = screen()?;
            Ok((image != initial && image != baseline).then_some(()))
        })?;
        drop(stream);
        let mut stream = subscription(&listener)?;
        writeln!(stream, "{idle}")?;
        wait("reconnected bar", || {
            Ok((screen()? == initial).then_some(()))
        })?;
        drop(bar);
        wait("bar removed", || Ok((screen()? == baseline).then_some(())))?;
        println!(
            "{} initial=true changed=true reconnected=true",
            binary.file_name().unwrap().to_string_lossy()
        );
    }
    Ok(())
}
