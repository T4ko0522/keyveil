//! Only compiled into the explicitly selected, isolated UI test.
use super::*;
use std::time::Instant;

// Monotonic time is shared by the parent and its freshly exec'd sample.
fn monotonic_us() -> u128 {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    Duration::new(
        now.tv_sec.try_into().unwrap(),
        now.tv_nsec.try_into().unwrap(),
    )
    .as_micros()
}

fn intervals([startup, grant, first, ready]: [u128; 4]) -> [u128; 6] {
    assert!(grant <= first && first <= ready);
    [
        startup,
        grant,
        first - grant,
        ready - first,
        ready,
        startup + ready,
    ]
}

#[test]
fn startup_precedes_the_request_and_is_counted_once() {
    assert_eq!(intervals([17, 2, 80, 461]), [17, 2, 78, 381, 461, 478]);
}

#[test]
fn percentile_uses_nearest_rank() {
    assert_eq!(percentiles(vec![4, 3, 10, 2, 1]), (3, 10));
    assert_eq!(percentiles((1..=20).collect()), (10, 19));
}

#[test]
#[ignore = "requires a disposable Wayland session and an isolated keyveild"]
fn measure_pinentry_input_ready() {
    measure_samples(false);
}

#[test]
#[ignore = "requires isolated Wayland, keyveild and space for a private test executable"]
fn measure_pinentry_cold_input_ready() {
    measure_samples(true);
}

fn measure_samples(cold: bool) {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").unwrap();
    assert_eq!(
        Some(runtime.clone()),
        std::env::var_os("KEYVEIL_ISOLATED_RUNTIME")
    );
    assert!(std::path::Path::new(&runtime).starts_with("/tmp"));
    crate::memory::protect().unwrap();
    if let Ok(spawn) = std::env::var("KEYVEIL_TIMING_SAMPLE") {
        let spawn = spawn.parse::<u128>().unwrap();
        let mut ui = RuneUi::load().unwrap();
        ui.render = measure;
        let mut output = Vec::new();
        let startup = monotonic_us() - spawn;
        START.lock().unwrap().replace(Instant::now());
        pinentry::run(
            &b"SETDESC Isolated%20timing%20probe\nGETPIN\nBYE\n"[..],
            &mut output,
            &mut ui,
            || None,
        )
        .unwrap();
        assert!(!output.windows(2).any(|s| s == b"D "));
        let [grant, first, ready] = RESULT
            .lock()
            .unwrap()
            .take()
            .expect("visible, interactive frame");
        println!("\nTIMING {startup} {grant} {first} {ready}");
        return;
    }
    let executable = std::env::current_exe().unwrap();
    let copy = cold.then(|| {
        let dir = tempfile::tempdir_in(&runtime).unwrap();
        let path = dir.path().join("pinentry-sample");
        std::fs::copy(&executable, &path).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        file.sync_all().unwrap();
        (dir, path, file)
    });
    let mut samples = Vec::<[u128; 4]>::new();
    for index in 0..21 {
        let program = if let Some((_, path, file)) = &copy {
            // Evict only the disposable copy, never a shared Cargo output.
            if index % 2 == 1 {
                rustix::fs::fadvise(file, 0, None, rustix::fs::Advice::DontNeed).unwrap();
            }
            path
        } else {
            &executable
        };
        let result = std::process::Command::new(program)
            .args([
                "--exact",
                "display::timing::measure_pinentry_input_ready",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("KEYVEIL_TIMING_SAMPLE", monotonic_us().to_string())
            .stderr(std::process::Stdio::inherit())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "sample {index} failed: {}",
            result.status
        );
        let text = String::from_utf8(result.stdout).unwrap();
        let times = text
            .lines()
            .find_map(|line| line.strip_prefix("TIMING "))
            .unwrap();
        samples.push(
            times
                .split_whitespace()
                .map(|s| s.parse::<u128>().unwrap())
                .collect::<Vec<_>>()
                .try_into()
                .unwrap(),
        );
    }
    println!(
        "first us [startup, grant, first frame, interactive, request total, total] {:?}",
        intervals(samples[0])
    );
    if cold {
        report("cold", samples.iter().skip(1).step_by(2).copied());
        report("warm", samples.iter().skip(2).step_by(2).copied());
    } else {
        report("warm", samples[1..].iter().copied());
    }
}

fn report(label: &str, samples: impl Iterator<Item = [u128; 4]> + Clone) {
    for (index, name) in [
        "startup",
        "grant",
        "first frame",
        "interactive",
        "request total",
        "total",
    ]
    .iter()
    .enumerate()
    {
        println!(
            "{label} {name} us p50/p95 {:?}",
            percentiles(samples.clone().map(|s| intervals(s)[index]).collect())
        );
    }
}

static START: Mutex<Option<Instant>> = Mutex::new(None);
static RESULT: Mutex<Option<[u128; 3]>> = Mutex::new(None);

fn percentiles(mut values: Vec<u128>) -> (u128, u128) {
    values.sort_unstable();
    (
        values[values.len().div_ceil(2) - 1],
        values[(95 * values.len()).div_ceil(100) - 1],
    )
}

fn measure(
    view: OverlayState,
    output: keyveil_core::Overlay,
    lease: Arc<lease::LeaseSignals>,
    _delivery: Option<Delivery>,
) -> Option<CredentialAnswer> {
    let start = START.lock().unwrap().take()?;
    let granted = start.elapsed().as_micros();
    run_panel(view, output, move |handle, stopped| {
        let panel = start.elapsed();
        let mut first = None;
        while start.elapsed() < Duration::from_secs(6)
            && !lease.revoked.load(Ordering::Acquire)
            && matches!(stopped.try_recv(), Err(mpsc::TryRecvError::Empty))
        {
            let (tx, rx) = mpsc::channel();
            handle.update(move |s, ctx| {
                let ready = ui::input_ready(s);
                ctx.after_presented(move |s: &mut OverlayState, outcome, _| {
                    if matches!(outcome, ui::PresentedOutcome::Presented(Some(_))) {
                        let _ = tx.send((start.elapsed().as_micros(), ready && ui::input_ready(s)));
                    } else {
                        eprintln!("no timed presentation: {outcome:?}");
                    }
                });
            });
            let (time, ready) = match rx.recv_timeout(Duration::from_secs(3)) {
                Ok(frame) => frame,
                Err(err) => {
                    eprintln!("presentation wait: {err:?}");
                    break;
                }
            };
            let initial = *first.get_or_insert(time);
            if ready && !lease.revoked.load(Ordering::Acquire) {
                RESULT.lock().unwrap().replace([granted, initial, time]);
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if RESULT.lock().unwrap().is_none() {
            eprintln!(
                "no interactive frame: grant {granted} us, panel {panel:?}, first {first:?} us, elapsed {:?}, revoked {}",
                start.elapsed(),
                lease.revoked.load(Ordering::Acquire)
            );
        }
        None
    })
}
