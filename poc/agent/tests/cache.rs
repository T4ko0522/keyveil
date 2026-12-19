use keyveil_agent::{DirectChild, Invocation, LaunchGate};
use std::time::{Duration, Instant};
fn fixture(use_auth_cache: bool, cache_available: bool) -> Invocation {
    let command = Invocation::parse(
        &[
            "--impact",
            "mock cache",
            "--",
            "/mock/unused-target",
            "literal argument",
        ]
        .map(String::from),
        "/tmp".into(),
    )
    .unwrap();
    let mut args = vec![
        "--impact".into(),
        "nonprivileged mock".into(),
        "--".into(),
        env!("CARGO_BIN_EXE_keyveil-agent-poc").into(),
        "mock-cache".into(),
        cache_available.to_string(),
    ];
    args.extend(command.sudo_arguments(use_auth_cache));
    Invocation::parse(&args, "/tmp".into()).unwrap()
}
fn run_case(use_auth_cache: bool, cache_available: bool) {
    let mut gate = LaunchGate::new(use_auth_cache);
    let started = Instant::now();
    gate.presented(Some(1), 0).unwrap();
    if use_auth_cache {
        assert!(!gate.ready(0));
        while started.elapsed() < Duration::from_secs(3) {
            let now = started.elapsed().as_millis() as u64;
            if now < 3000 {
                assert!(!gate.ready(now));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let launch_ms = started.elapsed().as_millis() as u64;
    let output = DirectChild::spawn(
        &fixture(use_auth_cache, cache_available),
        &mut gate,
        launch_ms,
    )
    .unwrap()
    .wait()
    .unwrap();
    assert!(output.status.success(), "mock fixture rejected request");
    assert_eq!(
        output.stdout,
        if use_auth_cache && cache_available {
            b"mock-cache-used\n".as_slice()
        } else {
            b"mock-authentication-required\n".as_slice()
        }
    );
    assert!(output.stderr.is_empty());
    if use_auth_cache {
        assert!(launch_ms >= 3000);
    }
    println!(
        "setting={use_auth_cache} mock_cache={cache_available} launch_ms={launch_ms} completion_ms={}",
        started.elapsed().as_millis()
    );
}
#[test]
fn disabled_cache_available() {
    run_case(false, true);
}
#[test]
fn disabled_cache_absent() {
    run_case(false, false);
}
#[test]
fn enabled_cache_available() {
    run_case(true, true);
}
#[test]
fn enabled_cache_absent() {
    run_case(true, false);
}
#[test]
fn cancellation_during_real_countdown_prevents_late_launch() {
    let mut gate = LaunchGate::new(true);
    let started = Instant::now();
    gate.presented(Some(1), 0).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(!gate.ready(started.elapsed().as_millis() as u64));
    gate.cancel();
    let cancelled_ms = started.elapsed().as_millis();
    while started.elapsed() < Duration::from_millis(3050) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let elapsed = started.elapsed().as_millis() as u64;
    assert!(!gate.ready(elapsed));
    assert!(DirectChild::spawn(&fixture(true, true), &mut gate, elapsed).is_err());
    println!("cancel_ms={cancelled_ms} rejected_launch_ms={elapsed}");
}
