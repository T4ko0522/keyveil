#![cfg(feature = "rune-ui")]
use keyveil_overlay::{Event, OverlayState, Scene, ui};
use std::{collections::BTreeSet, time::Instant};

// Fixed simulation time; do not infer compositor presentation times from this probe.
#[test]
#[ignore = "headless frame timing probe"]
fn profile_panel_transitions() {
    for hz in [60usize, 120] {
        let mut state = OverlayState::new(Scene::Agent);
        state.command = "sudo /bin/true".into();
        state.details = "Review command".into();
        let mut rt =
            rune::Runtime::new(state, ui::view, ui::OVERLAY_SIZE, rune::Env::new(true, 1.));
        rt.poll = Some(ui::poll);
        let dt = 1. / hz as f64;
        for _ in 0..hz {
            rt.frame(dt);
        }
        let mut timings = Vec::with_capacity(4 * hz);
        let mut ends = Vec::new();
        for event in [
            Event::ToggleCollapse,
            Event::Hover(true),
            Event::Hover(false),
            Event::ToggleCollapse,
        ] {
            rt.update(|s, tx| {
                s.event(event);
                tx.animated();
            });
            let mut widths = BTreeSet::new();
            let mut last = 0;
            for frame in 0..hz {
                let start = Instant::now();
                rt.frame(dt);
                timings.push(start.elapsed().as_nanos());
                let mut header = 0;
                for &[l, t, r, b] in rt.hit_regions() {
                    assert!(
                        0. <= l
                            && l < r
                            && r <= ui::OVERLAY_SIZE.0
                            && 0. <= t
                            && t < b
                            && b <= ui::OVERLAY_SIZE.1,
                        "{event:?} {frame}: {l} {t} {r} {b}"
                    );
                    if t.round() == 4. {
                        header = header.max((r - l).round() as i32);
                    }
                }
                assert!(header > 0, "{event:?} {frame} {:?}", rt.hit_regions());
                widths.insert(header);
                last = header;
            }
            eprintln!("{hz}Hz {event:?} distinct={} last={last}", widths.len());
            assert!(widths.len() > 2);
            ends.push(last);
        }
        assert!(ends[0] < ends[1]);
        assert_eq!(&ends[..2], &ends[2..]);
        timings.sort_unstable();
        let n = timings.len();
        eprintln!(
            "hz={hz} frames={n} median_us={} p95_us={} max_us={} over_interval={}",
            (timings[n / 2 - 1] + timings[n / 2]) / 2_000,
            timings[(n * 95).div_ceil(100) - 1] / 1_000,
            timings[n - 1] / 1_000,
            timings
                .iter()
                .filter(|&&x| x * hz as u128 > 1_000_000_000)
                .count()
        );
    }
}
