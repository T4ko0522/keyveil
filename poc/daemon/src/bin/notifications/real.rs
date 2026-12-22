//! Real mako on a private bus and headless sway-unwrapped with Xwayland disabled.
//! No inherited desktop sockets. The compositor uses a private process group.
#[path = "bars.rs"]
mod bars;
use super::*;
use std::os::unix::{fs::FileTypeExt, process::CommandExt};
struct Compositor(Process);
impl Drop for Compositor {
    fn drop(&mut self) {
        unsafe {
            libc::kill(-(self.0.0.id() as i32), libc::SIGKILL);
        }
    }
}
fn in_fixture(cwd: &Path, root: &Path) -> bool {
    // Linux appends this suffix to the cwd symlink after directory removal.
    cwd.starts_with(root)
        || cwd
            .as_os_str()
            .as_encoded_bytes()
            .strip_suffix(b" (deleted)")
            == Some(root.as_os_str().as_encoded_bytes())
}
fn root_cwds(root: &Path) -> usize {
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            fs::read_link(entry.path().join("cwd")).is_ok_and(|cwd| in_fixture(&cwd, root))
        })
        .count()
}
#[track_caller]
fn ensure(stage: &str, ok: bool) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "isolated notification {stage} failed at {}",
            std::panic::Location::caller()
        )))
    }
}
#[track_caller]
fn wait<T>(stage: &str, mut observe: impl FnMut() -> io::Result<Option<T>>) -> io::Result<T> {
    let started = Instant::now();
    loop {
        let observation = observe().map_err(|error| {
            io::Error::new(error.kind(), format!("notification {stage}: {error}"))
        })?;
        if let Some(value) = observation {
            if started.elapsed() >= Duration::from_secs(3) {
                eprintln!(
                    "slow observation {stage} at {} elapsed_ms={}",
                    std::panic::Location::caller(),
                    started.elapsed().as_millis()
                );
            }
            return Ok(value);
        }
        if started.elapsed() >= Duration::from_secs(15) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "notification {stage} timeout at {}",
                    std::panic::Location::caller()
                ),
            ));
        }
        thread::sleep(Duration::from_millis(30));
    }
}
fn trace_session(
    states: impl IntoIterator<Item = io::Result<State>>,
    mut output: impl Write,
) -> io::Result<()> {
    let started = Instant::now();
    let mut locked = false;
    for state in states {
        let state = state?;
        if locked != (state == State::Locked) {
            locked = state == State::Locked;
            writeln!(
                output,
                "fixture session locked={locked} elapsed_ms={}",
                started.elapsed().as_millis()
            )?;
        }
    }
    Ok(())
}
fn command(binary: &Path, root: &Path, address: &str, display: Option<&Path>) -> Command {
    let mut command = Command::new(binary);
    command
        .env_clear()
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root)
        .env("XDG_RUNTIME_DIR", root)
        .env("XDG_SESSION_ID", "fixture")
        .env("DBUS_SYSTEM_BUS_ADDRESS", address)
        .env("DBUS_SESSION_BUS_ADDRESS", address)
        .env("PATH", root.join("bin"))
        .env("LANG", "C.UTF-8")
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(display) = display {
        command.env("WAYLAND_DISPLAY", display);
    }
    command
}
fn ids(bytes: &[u8]) -> io::Result<Vec<u32>> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| io::ErrorKind::InvalidData)?;
    value
        .as_array()
        .ok_or(io::ErrorKind::InvalidData)?
        .iter()
        .map(|entry| {
            let id = entry
                .as_object()
                .and_then(|entry| entry.get("id"))
                .and_then(serde_json::Value::as_u64)
                .ok_or(io::ErrorKind::InvalidData)?;
            u32::try_from(id).map_err(|_| io::ErrorKind::InvalidData.into())
        })
        .collect()
}
fn listed(makoctl: &Path, root: &Path, address: &str) -> io::Result<Option<Vec<u32>>> {
    let output = command(makoctl, root, address, None)
        .args(["list", "-j"])
        .stdout(Stdio::piped())
        .output()?;
    if !output.status.success() {
        return Ok(None);
    }
    Ok(Some(ids(&output.stdout)?))
}
fn capture(grim: &Path, root: &Path, address: &str, display: &Path) -> io::Result<Vec<u8>> {
    let output = command(grim, root, address, Some(display))
        .args(["-o", "HEADLESS-1", "-t", "ppm", "-"])
        .stdout(Stdio::piped())
        .output()?;
    ensure(
        "screen capture",
        output.status.success() && output.stdout.len() > 800 * 600 * 3,
    )?;
    Ok(output.stdout)
}
pub(super) fn probe(paths: &[PathBuf], bars: bool) -> io::Result<()> {
    let [program, sway, first, second, grim, bus_binary] = paths else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = Scratch(env::temp_dir().join(format!(
        "keyveil-real-notifications-{}-{stamp}",
        std::process::id()
    )));
    directory(&root.0)?;
    directory(&root.0.join("keyveil"))?;
    directory(&root.0.join("bin"))?;
    fs::write(
        root.0.join("sway.conf"),
        "xwayland disable\noutput * mode 800x600\noutput * bg #132435 solid_color\ndefault_border none\n",
    )?;
    fs::write(
        root.0.join("mako.conf"),
        "background-color=#ee4400\ntext-color=#ffffff\nborder-size=2\ndefault-timeout=0\nwidth=300\nheight=120\nfont=monospace 12\n",
    )?;
    let waiting = root.0.join("waiting");
    fs::write(&waiting, "")?;
    let config = root.0.join("keyveil/config.toml");
    let base = format!(
        "[logging]\nlevel='off'\n[touch]\nwaiting_file='{}'\n",
        waiting.display()
    );
    fs::write(
        &config,
        format!("{base}\n[notifications]\nwaiting_after_seconds=1\n"),
    )?;
    let mut bus = Process(
        Command::new(bus_binary)
            .args(["--session", "--nofork", "--print-address=1"])
            .arg(format!(
                "--address=unix:path={}",
                root.0.join("bus.sock").display()
            ))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let mut address = String::new();
    BufReader::new(bus.0.stdout.take().unwrap()).read_line(&mut address)?;
    let address = address.trim();
    let connection = zbus::blocking::connection::Builder::address(address)
        .map_err(io::Error::other)?
        .name("org.freedesktop.login1")
        .map_err(io::Error::other)?
        .serve_at(
            "/org/freedesktop/login1/session/fixture",
            keyveil_daemon_poc::fixture::LoginSession,
        )
        .map_err(io::Error::other)?
        .serve_at("/org/freedesktop/login1", LoginManager)
        .map_err(io::Error::other)?
        .build()
        .map_err(io::Error::other)?;
    let sway = Compositor(Process(
        command(sway, &root.0, address, None)
            .env("WLR_BACKENDS", "headless")
            .env("WLR_HEADLESS_OUTPUTS", "1")
            .env("WLR_RENDERER", "pixman")
            .args(["-c", "sway.conf"])
            .process_group(0)
            .spawn()?,
    ));
    let display = wait("Wayland socket startup", || {
        Ok(fs::read_dir(&root.0)?
            .flatten()
            .find(|entry| {
                entry.file_name().to_string_lossy().starts_with("wayland-")
                    && entry.file_type().is_ok_and(|kind| kind.is_socket())
            })
            .map(|entry| entry.path()))
    })?;
    if bars {
        return bars::probe(&root.0, address, &display, program, first, second, grim);
    }
    let (daemon, mako, makoctl) = (program, first, second);
    fs::copy(daemon, root.0.join("bin/keyveild"))?;
    fs::copy(env::current_exe()?, root.0.join("bin/keyveil"))?;
    let mako = Process(
        command(mako, &root.0, address, Some(&display))
            .args(["--config", root.0.join("mako.conf").to_str().unwrap()])
            .spawn()?,
    );
    wait("mako startup", || {
        Ok(listed(makoctl, &root.0, address)?.filter(Vec::is_empty))
    })?;
    let baseline = capture(grim, &root.0, address, &display)?;
    let daemon = Process(
        command(
            &root.0.join("bin/keyveild"),
            &root.0,
            address,
            Some(&display),
        )
        .spawn()?,
    );
    let socket = root.0.join("keyveil/daemon.sock");
    let mut session = wait("daemon idle startup", || {
        let Ok(mut client) = StatusClient::connect(&socket, true) else {
            return Ok(None);
        };
        Ok((client.read()?.state == State::Idle).then_some(client))
    })?;
    // Keep the same subscription so even short locks between observations are visible.
    let trace = thread::spawn(move || {
        let states = std::iter::from_fn(|| match session.read() {
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => None,
            result => Some(result.map(|status| status.state)),
        });
        trace_session(states, io::stderr())
    });
    thread::sleep(Duration::from_millis(100));
    let mut changed = Vec::new();
    let mut notification_ids = Vec::new();
    for reload in [false, true] {
        let held = fs::File::open(&waiting)?;
        let id = wait("waiting notification listing", || {
            Ok(listed(makoctl, &root.0, address)?
                .filter(|ids| ids.len() == 1)
                .map(|ids| ids[0]))
        })?;
        notification_ids.push(id);
        let pixels = wait("waiting notification pixels", || {
            let pixels = capture(grim, &root.0, address, &display)?;
            let count = baseline.iter().zip(&pixels).filter(|(a, b)| a != b).count();
            Ok((count > 1000).then_some(count))
        })?;
        changed.push(pixels);
        if reload {
            fs::write(&config, &base)?;
            ensure(
                "configuration reload",
                Client::connect(&socket)?.send(&Request::Reload)? == Event::Reloaded,
            )?;
        }
        // Closing the held file ends waiting. For reload it remains open until disappearance.
        if !reload {
            drop(held);
        } else {
            wait("reload notification removal", || {
                Ok(listed(makoctl, &root.0, address)?.filter(Vec::is_empty))
            })?;
            wait("reload pixel removal", || {
                Ok((capture(grim, &root.0, address, &display)? == baseline).then_some(()))
            })?;
            thread::sleep(Duration::from_millis(1200));
            ensure(
                "reload notification remains absent",
                listed(makoctl, &root.0, address)?.is_some_and(|ids| ids.is_empty()),
            )?;
            drop(held);
        }
        wait("waiting end notification removal", || {
            Ok(listed(makoctl, &root.0, address)?.filter(Vec::is_empty))
        })?;
        wait("waiting end pixel removal", || {
            Ok((capture(grim, &root.0, address, &display)? == baseline).then_some(()))
        })?;
    }
    ensure(
        "distinct notification IDs",
        notification_ids[0] != notification_ids[1],
    )?;
    wait("notification helper cleanup", || {
        Ok(fs::read_to_string(root.0.join("helper-pids"))
            .ok()
            .filter(|pids| {
                pids.lines().count() == 2
                    && pids
                        .lines()
                        .all(|pid| !Path::new(&format!("/proc/{pid}")).exists())
            }))
    })?;
    let pids = [daemon.0.id(), mako.0.id(), sway.0.0.id(), bus.0.id()];
    drop(daemon);
    trace
        .join()
        .map_err(|_| io::Error::other("session trace panicked"))??;
    drop(mako);
    drop(sway);
    drop(connection);
    drop(bus);
    ensure(
        "child process cleanup",
        pids.iter()
            .all(|pid| !Path::new(&format!("/proc/{pid}")).exists()),
    )?;
    wait("fixture process cleanup", || {
        Ok((root_cwds(&root.0) == 0).then_some(()))
    })?;
    let path = root.0.clone();
    drop(root);
    ensure(
        "fixture directory cleanup",
        !path.exists() && root_cwds(&path) == 0,
    )?;
    println!(
        "real_mako_waiting_visible=true close_removed_pixels=true reload_removed_pixels=true reload_no_resend=true changed_channels={changed:?} children_reaped=true sockets_removed=true"
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_trace_identifies_a_transient_lock() {
        let mut trace = Vec::new();
        trace_session(
            [State::Idle, State::Locked, State::Idle].map(Ok),
            &mut trace,
        )
        .unwrap();
        let trace = String::from_utf8(trace).unwrap();
        assert!(trace.contains("session locked=true elapsed_ms="));
        assert!(trace.contains("session locked=false elapsed_ms="));
    }
    #[test]
    fn failure_identifies_the_notification_stage() {
        let error = ensure("reload notification removal", false).unwrap_err();
        assert!(error.to_string().contains("reload notification removal"));
    }
    #[test]
    fn observation_error_retains_its_kind_and_stage() {
        let error = wait::<()>("waiting notification listing", || {
            Err(io::ErrorKind::InvalidData.into())
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("waiting notification listing"));
    }
    #[test]
    fn only_the_current_fixture_counts_for_cleanup() {
        let root = Path::new("/tmp/keyveil-real-notifications-12");
        for (suffix, expected) in [
            ("", true),
            ("/bin", true),
            (" (deleted)", true),
            ("3", false),
            ("3 (deleted)", false),
        ] {
            assert_eq!(
                in_fixture(Path::new(&format!("{}{suffix}", root.display())), root),
                expected
            );
        }
    }
    #[test]
    fn reads_ids_from_mako_json_without_reporting_notification_contents() {
        assert_eq!(
            ids(b"[\n {\n \"id\": 12,\n \"summary\": \"Keyveil\"\n }\n]").unwrap(),
            vec![12]
        );
        assert!(ids(b"[]").unwrap().is_empty());
        assert_eq!(ids(br#"[{"id":12},{"id":13}]"#).unwrap(), vec![12, 13]);
        for invalid in [
            br#"{}"#.as_slice(),
            br#"[{"summary":"dummy"}]"#,
            br#"[{"id":"12"}]"#,
            br#"[{"id":4294967296}]"#,
            br#"null"#,
        ] {
            assert!(ids(invalid).is_err());
        }
        assert!(ids(b"{\n \"id\":bad\n}").is_err());
    }
}
