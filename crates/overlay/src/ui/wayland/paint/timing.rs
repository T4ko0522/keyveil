//! Opt-in measurements on a real output. No daemon, credential or command path.
mod raster;
mod stats;

use super::{RawDisplayHandle, RawWindowHandle, SurfacePresentation};
use crate::{Event, OverlayState, Scene, ui};
use rustix::time::{ClockId, clock_gettime};
use std::{
    sync::{Mutex, OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Samples {
    times: Vec<Instant>,
    identical: Vec<Instant>,
}

static SAMPLES: OnceLock<Mutex<Samples>> = OnceLock::new();

pub(super) struct Feedback {
    surface: SurfacePresentation,
    outcomes: Vec<(u64, ui::PresentedOutcome)>,
}

impl Feedback {
    pub(super) fn attach((display, window): (RawDisplayHandle, RawWindowHandle)) -> Option<Self> {
        SAMPLES.get()?;
        Some(Self {
            surface: SurfacePresentation::from_raw_handles(display, window).unwrap(),
            outcomes: Vec::new(),
        })
    }

    // Use an independent feedback queue so the probe never consumes an application callback.
    pub(super) fn sample(&mut self, identical: bool) {
        self.surface.poll_outcomes(&mut self.outcomes);
        let mut samples = SAMPLES.get().unwrap().lock().unwrap();
        for (_, outcome) in &self.outcomes {
            if let Some(at) = outcome.presented_at() {
                samples.times.push(at);
            }
        }
        if identical {
            samples.identical.push(Instant::now());
        }
        self.surface.request_feedback().unwrap();
    }
}

fn cpu_time() -> Duration {
    clock_gettime(ClockId::ProcessCPUTime).try_into().unwrap()
}

fn measure(panel: ui::Panel) {
    let ms = Duration::from_millis;
    thread::sleep(ms(850));
    let mut windows = Vec::new();
    for run in 1..=4 {
        let (mut elapsed, mut used) = (Duration::ZERO, Duration::ZERO);
        let (mut opening, mut open_used) = (Duration::ZERO, Duration::ZERO);
        for step in 0..6 {
            let (sent, received) = mpsc::channel();
            let start = Instant::now();
            let before = cpu_time();
            panel.update(move |state, tx| {
                assert!(!state.closed && !state.hidden && !state.peeking);
                assert_eq!(state.expanded(), step % 2 == 0);
                state.event(Event::ToggleCollapse);
                tx.animated();
                sent.send(state.expanded()).unwrap();
            });
            thread::sleep(ms(300));
            let cpu = cpu_time() - before;
            let end = Instant::now();
            let expanded = received
                .try_recv()
                .expect("toggle was not processed within 300 ms");
            assert_eq!(expanded, step % 2 == 1);
            elapsed += end - start;
            used += cpu;
            if expanded {
                opening += end - start;
                open_used += cpu;
            }
            windows.push(start..end);
            thread::sleep(ms(400));
        }
        if SAMPLES.get().is_none() {
            println!(
                "run {run} CPU {:.2}% opening {:.2}%",
                100. * used.div_duration_f64(elapsed),
                100. * open_used.div_duration_f64(opening)
            );
        }
    }
    // One more commit drains the last animation's feedback outside the measured window.
    let (send, recv) = mpsc::channel();
    panel.after_presented(move |state, outcome, _| {
        send.send(ui::command_visible(state) && outcome.presented_at().is_some())
            .unwrap();
    });
    assert!(recv.recv_timeout(ms(2000)).unwrap());
    if let Some(samples) = SAMPLES.get() {
        let samples = samples.lock().unwrap();
        let mut intervals = Vec::new();
        let mut identical = 0;
        for window in windows {
            let pairs = stats::intervals(&samples.times, window.start, window.end);
            assert!(!pairs.is_empty(), "no presentation intervals during toggle");
            intervals.extend(pairs);
            identical += samples
                .identical
                .iter()
                .filter(|t| window.contains(t))
                .count();
        }
        intervals.sort_unstable();
        let n = intervals.len();
        let p95 = intervals[(n * 95).div_ceil(100) - 1];
        let long = intervals
            .iter()
            .filter(|&&gap| gap > ms(1000) / 240)
            .count();
        println!("p95 {p95:?} over 1.5 periods at 360 Hz {long}/{n} identical commits {identical}");
    }
}

#[test]
#[ignore = "displays a mock panel on the selected Wayland output for 18 seconds"]
fn measure_panel_motion() {
    let output = std::env::var("KEYVEIL_TIMING_OUTPUT").unwrap();
    assert!(!output.is_empty());
    match std::env::var("KEYVEIL_TIMING_METRIC").unwrap().as_str() {
        "cpu" => {}
        "frames" => {
            SAMPLES.get_or_init(Mutex::default);
        }
        _ => panic!("expected cpu or frames"),
    }
    let mut state = OverlayState::new(Scene::Agent);
    if let Ok(width) = std::env::var("KEYVEIL_TIMING_WIDTH") {
        state.theme.width = width.parse().unwrap();
        assert!((380.0..=1200.0).contains(&state.theme.width));
    }
    state.heading = Some("表示時間の計測".into());
    state.details = "模擬要求 · 認証と実行は行いません".into();
    state.command = "printf preview".into();
    let policy = keyveil_core::Overlay {
        output: Some(output),
        ..Default::default()
    };
    let (send, recv) = mpsc::channel();
    ui::launch(state, policy, move |panel, app| {
        let quit = app.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(25));
            quit.quit();
        });
        panel.clone().after_presented(move |_, outcome, _| {
            assert!(outcome.presented_at().is_some());
            thread::spawn(move || {
                measure(panel);
                send.send(()).unwrap();
                app.quit();
            });
        });
    })
    .unwrap();
    recv.try_recv().expect("incomplete motion sample");
}
