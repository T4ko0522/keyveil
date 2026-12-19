use keyveil_daemon::{Status, StatusClient};
use std::{
    io::{self, Write},
    path::Path,
};

pub fn show(path: &Path, args: &[String], out: &mut impl Write) -> io::Result<()> {
    let (watch, json) = options(args)?;
    let mut client = StatusClient::connect(path, watch)?;
    loop {
        write_status(out, &client.read()?, json)?;
        out.flush()?;
        if !watch {
            return Ok(());
        }
    }
}
fn options(args: &[String]) -> io::Result<(bool, bool)> {
    let mut watch = false;
    let mut json = false;
    for arg in args {
        match arg.as_str() {
            "--watch" if !watch => watch = true,
            "--json" if !json => json = true,
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        }
    }
    Ok((watch, json))
}
fn write_status(out: &mut impl Write, status: &Status, json: bool) -> io::Result<()> {
    if json {
        serde_json::to_writer(&mut *out, status)?;
        writeln!(out)
    } else {
        writeln!(
            out,
            "{:?} {}queued={} elapsed={}s",
            status.state,
            status
                .kind
                .map_or_else(String::new, |kind| format!("{kind:?} ")),
            status.queued,
            status.elapsed_ms / 1000
        )
    }
}
pub fn reload(path: &Path) -> io::Result<()> {
    let mut client = keyveil_daemon::Client::connect(path)?;
    match client.send(&keyveil_daemon::Command::Reload)? {
        keyveil_daemon::Event::Reloaded => Ok(()),
        _ => Err(io::Error::other("configuration reload rejected")),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_reads_initial_frame_and_outputs_public_json() {
        use std::os::unix::net::UnixListener;
        let path = std::env::temp_dir().join(format!("keyveil-status-{}.sock", std::process::id()));
        let listener = UnixListener::bind(&path).unwrap();
        let thread = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let command: keyveil_daemon::Command =
                serde_json::from_slice(&keyveil_daemon::read_frame(&mut reader).unwrap()).unwrap();
            assert!(matches!(
                command,
                keyveil_daemon::Command::Status { watch: false }
            ));
            serde_json::to_writer(
                &mut stream,
                &Status {
                    state: keyveil_daemon::State::Idle,
                    kind: None,
                    queued: 0,
                    elapsed_ms: 0,
                },
            )
            .unwrap();
            writeln!(stream).unwrap();
        });
        let mut out = Vec::new();
        show(&path, &["--json".into()], &mut out).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out).unwrap()["state"],
            "idle"
        );
        assert_eq!(out.iter().filter(|b| **b == b'\n').count(), 1);
        thread.join().unwrap();
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn reload_reports_daemon_rejection() {
        use std::os::unix::net::UnixListener;
        let path = std::env::temp_dir().join(format!("keyveil-reload-{}.sock", std::process::id()));
        let listener = UnixListener::bind(&path).unwrap();
        let thread = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let command: keyveil_daemon::Command =
                serde_json::from_slice(&keyveil_daemon::read_frame(&mut reader).unwrap()).unwrap();
            assert!(matches!(command, keyveil_daemon::Command::Reload));
            writeln!(stream, "\"Rejected\"").unwrap();
        });
        assert!(reload(&path).is_err());
        thread.join().unwrap();
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn status_options_reject_unknown_and_duplicate_flags() {
        assert_eq!(
            options(&["--watch".into(), "--json".into()]).unwrap(),
            (true, true)
        );
        assert!(options(&["--watch".into(), "--watch".into()]).is_err());
        assert!(options(&["--cancel".into()]).is_err());
    }
}
