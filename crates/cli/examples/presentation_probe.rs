//! Run via the private Wayland PoC. The only child is this example in marker mode.
use keyveil_agent::{DirectChild, Invocation, LaunchGate};
use keyveil_overlay::{Event, OverlayState, Scene, ui};
use std::{
    env,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

fn main() -> Result<(), String> {
    match env::args().nth(1).as_deref() {
        Some("--marker") => {
            println!("marker");
            return Ok(());
        }
        Some("--isolated") => {}
        _ => return Err("use the wayland --timing fixture".into()),
    }
    let root = env::current_dir().unwrap();
    let socket = env::var_os("WAYLAND_DISPLAY").unwrap();
    assert!(
        std::path::Path::new(&socket).parent() == Some(&root)
            && root
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("keyveil-wayland-")
    );
    let exe = env::current_exe().unwrap();
    let invocation = Invocation::parse(
        &["--impact", "test", "--", exe.to_str().unwrap(), "--marker"].map(String::from),
        root,
    )
    .unwrap();
    let mut state = OverlayState::new(Scene::Agent);
    state.command = "presentation_probe --marker".into();
    state.details = "Isolated timing check".into();
    let (done, completed) = mpsc::channel();
    ui::launch(state, Default::default(), move |overlay, app| {
        let watchdog = app.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(90));
            watchdog.quit();
        });
        thread::spawn(move || {
            let start = Instant::now();
            let now = || start.elapsed().as_millis() as u64;
            let mut gate = LaunchGate::new(false);
            // Wait for initial mapping and entry animation before sampling.
            loop {
                let (send, recv) = mpsc::channel();
                overlay.update_if(move |s, _| {
                    let _ = send.send(ui::command_visible(s));
                    false
                });
                if recv.recv_timeout(Duration::from_secs(60)).unwrap() {
                    break;
                }
                thread::sleep(Duration::from_millis(30));
            }
            let mut times = Vec::new();
            for i in 0..=72 {
                let (send, recv) = mpsc::channel();
                overlay.update(move |s, tx| {
                    let generation = s.presentation_generation();
                    let permit = s.launch_permit();
                    tx.after_presented(move |s: &mut OverlayState, outcome, _| {
                        let valid =
                            s.presentation_generation() == generation && ui::command_visible(s);
                        let _ = send.send((outcome, valid, permit));
                    });
                    if i == 0 || i == 36 {
                        s.event(Event::ToggleCollapse);
                        tx.animated();
                    }
                });
                let (outcome, valid, permit) = recv.recv_timeout(Duration::from_secs(15)).unwrap();
                let ui::PresentedOutcome::Presented(Some(at)) = outcome else {
                    panic!("no presentation clock: {outcome:?}")
                };
                times.push(at);
                if i <= 36 {
                    assert!(!valid && !permit.commit() && !gate.ready(now()));
                } else if i == 37 {
                    assert!(valid);
                    gate.presented(Some(now()), now()).unwrap();
                    assert!(gate.ready(now()));
                    let (ack, received) = mpsc::channel();
                    overlay.update(move |s, _| {
                        s.event(Event::Selection(true));
                        s.event(Event::Selection(false));
                        let _ = ack.send(());
                    });
                    received.recv_timeout(Duration::from_secs(2)).unwrap();
                    assert!(!permit.commit());
                    gate.hold(now());
                    assert!(!gate.ready(now()));
                } else if i == 72 {
                    assert!(valid);
                    gate.presented(Some(now()), now()).unwrap();
                    assert!(permit.commit());
                    let out = DirectChild::spawn(&invocation, &mut gate, now())
                        .unwrap()
                        .wait_observed(&mut gate)
                        .unwrap();
                    assert!(out.status.success() && out.stdout == b"marker\n");
                    assert!(!permit.commit() && !gate.ready(now()));
                }
            }
            let mut gaps = times
                .windows(2)
                .map(|w| w[1].checked_duration_since(w[0]).unwrap().as_micros())
                .collect::<Vec<_>>();
            gaps.sort_unstable();
            println!(
                "stale_rejected=true held_after_feedback=true marker_once=true intervals={} median_us={} p95_us={} max_us={}",
                gaps.len(),
                (gaps[35] + gaps[36]) / 2,
                gaps[68],
                gaps[71]
            );
            done.send(()).unwrap();
            app.quit();
        });
    })?;
    completed
        .try_recv()
        .map_err(|_| "probe incomplete".to_string())
}
