use super::*;

fn cpu_ticks(pid: u32) -> io::Result<(u64, u64)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat"))?;
    let tail = stat.rsplit_once(')').ok_or(io::ErrorKind::InvalidData)?.1;
    let fields = tail.split_whitespace().collect::<Vec<_>>();
    let number = |index: usize| {
        fields
            .get(index)
            .ok_or(io::ErrorKind::InvalidData)?
            .parse::<u64>()
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
    };
    Ok((number(11)? + number(12)?, number(13)? + number(14)?))
}
fn rss_kib(pid: u32) -> io::Result<u64> {
    let status = fs::read_to_string(format!("/proc/{pid}/status"))?;
    status
        .lines()
        .find_map(|s| s.strip_prefix("VmRSS:"))
        .and_then(|s| s.split_whitespace().next())
        .ok_or(io::ErrorKind::InvalidData)?
        .parse()
        .map_err(|_| io::ErrorKind::InvalidData.into())
}
fn ready(client: &mut Client, id: &str) -> io::Result<()> {
    let start = Instant::now();
    loop {
        let event = client.send(&Request::Request {
            id: id.into(),
            kind: Kind::Interaction,
            deadline_ms: now() + 10000,
        })?;
        if event == (Event::Granted { id: id.into() }) {
            return Ok(());
        }
        if event != Event::Rejected {
            return Err(io::Error::other("unexpected request state"));
        }
        if start.elapsed() > Duration::from_secs(5) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(Duration::from_millis(10));
    }
}
pub(super) fn run(pid: u32, root: &Path, socket: &Path, bus: &Bus) -> io::Result<()> {
    // Ensure the subscription is ready and release the warm-up request before idle samples.
    let mut client = Client::connect(socket)?;
    ready(&mut client, "warmup")?;
    client.send(&Request::Release {
        id: "warmup".into(),
    })?;
    drop(client);
    for sample in 1..=3 {
        let before = cpu_ticks(pid)?;
        let started = Instant::now();
        thread::sleep(Duration::from_secs(5));
        let wall_ms = started.elapsed().as_secs_f64() * 1000.;
        let after = cpu_ticks(pid)?;
        println!(
            "idle_sample={sample} wall_ms={wall_ms:.3} daemon_ticks={} reaped_child_ticks={} rss_kib={}",
            after.0 - before.0,
            after.1 - before.1,
            rss_kib(pid)?
        );
    }
    let mut durations = Vec::new();
    let mut client = Client::connect(socket)?;
    for sample in 1..=30 {
        let id = format!("latency-{sample}");
        ready(&mut client, &id)?;
        let started = Instant::now();
        bus.locked(true)?;
        bus.locked(false)?;
        loop {
            let event = client.send(&Request::Poll)?;
            if event == (Event::Revoked { id: id.clone() }) {
                break;
            }
            if started.elapsed() > Duration::from_secs(5) {
                return Err(io::Error::other("lock notification timeout"));
            }
            thread::sleep(Duration::from_millis(1));
        }
        let elapsed = started.elapsed().as_secs_f64() * 1000.;
        durations.push(elapsed);
        println!("lock_sample={sample} observed_revocation_ms={elapsed:.3}");
        client.send(&Request::Release { id })?;
        // Drain the second notification before starting the next independent request.
        thread::sleep(Duration::from_millis(50));
    }
    durations.sort_by(f64::total_cmp);
    println!(
        "lock_samples=30 min_ms={:.3} median_ms={:.3} p95_ms={:.3} max_ms={:.3} observer_poll_ms=1 loginctl_fixture=unlocked",
        durations[0],
        (durations[14] + durations[15]) / 2.,
        durations[28],
        durations[29]
    );
    assert_eq!(fs::read_to_string(root.join("session-state"))?, "unlocked");
    Ok(())
}

pub(super) fn live(daemon: &Path, root: &Path) -> io::Result<()> {
    let session = env::var_os("XDG_SESSION_ID").ok_or(io::ErrorKind::NotFound)?;
    let live_root = root.join("live");
    fs::create_dir(&live_root)?;
    fs::set_permissions(&live_root, fs::Permissions::from_mode(0o700))?;
    fs::create_dir(live_root.join("keyveil"))?;
    fs::set_permissions(live_root.join("keyveil"), fs::Permissions::from_mode(0o700))?;
    fs::write(
        live_root.join("keyveil/config.toml"),
        "[logging]\nlevel='off'\n",
    )?;
    let mut child = Process(
        isolated(daemon, &live_root)
            .env("XDG_SESSION_ID", session)
            .env("PATH", "/run/current-system/sw/bin")
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                "unix:path=/run/dbus/system_bus_socket",
            )
            .spawn()?,
    );
    let socket = live_root.join("keyveil/daemon.sock");
    let start = Instant::now();
    while !socket.exists() {
        if child.0.try_wait()?.is_some() || start.elapsed() > Duration::from_secs(5) {
            return Err(io::Error::other("live monitor startup"));
        }
        thread::sleep(Duration::from_millis(10));
    }
    let start = Instant::now();
    loop {
        let status = keyveil_daemon::StatusClient::connect(&socket, false)?.read()?;
        if status.state == keyveil_daemon::State::Idle {
            break;
        }
        if start.elapsed() > Duration::from_secs(10) {
            return Err(io::Error::other("live logind monitor did not become idle"));
        }
        thread::sleep(Duration::from_millis(50));
    }
    println!("live_monitor_idle=true");
    for sample in 1..=3 {
        let before = cpu_ticks(child.0.id())?;
        let started = Instant::now();
        thread::sleep(Duration::from_secs(5));
        let after = cpu_ticks(child.0.id())?;
        println!(
            "live_idle_sample={sample} wall_ms={:.3} daemon_ticks={} reaped_child_ticks={} rss_kib={}",
            started.elapsed().as_secs_f64() * 1000.,
            after.0 - before.0,
            after.1 - before.1,
            rss_kib(child.0.id())?
        );
    }
    Ok(())
}
