//! Compare identical retained buffers. This does not simulate compositor presentation.
use super::{Event, Instant, OverlayState, Scene, cpu_time, ui};
use crate::ui::wayland::paint::{CpuPainter, Target, paint_frame};
use std::time::Duration;

#[derive(Default)]
struct Cost {
    cpu: Duration,
    wall: Vec<Duration>,
}

#[test]
#[ignore = "CPU painting at fixed 360 Hz simulation steps"]
fn compare_retained_paint() {
    let dt = 1. / 360.;
    for (width, scale) in [(604., 1.), (800., 1.), (1200., 1.), (604., 2.)] {
        let mut state = OverlayState::new(Scene::Agent);
        state.command = "printf preview".into();
        state.details = "Review command".into();
        state.theme.width = width;
        state.theme.scale = scale;
        let size = ui::overlay_size(&state.theme);
        let pixels = (size.0 as u32, size.1 as u32);
        let mut rt = rune::Runtime::new(state, ui::view, size, rune::Env::new(true, 1.));
        rt.poll = Some(ui::poll);
        rune_host::overlay::surface::apply_attached_cpu_renderer(rt.core_mut());
        rune_host::render::cpu_boot::attach_text(&mut rt.core_mut().text.atlas);
        let mut painters = [1, 4].map(CpuPainter::new);
        let mut buffers = [(); 2].map(|_| vec![0; (pixels.0 * pixels.1 * 4) as usize]);
        for _ in 0..360 {
            rt.frame(dt);
        }
        for (painter, buffer) in painters.iter_mut().zip(&mut buffers) {
            let target = Target::new(buffer, pixels.0, pixels.1);
            paint_frame(painter, rt.core_mut(), pixels, target).unwrap();
        }
        let mut samples: [[Cost; 2]; 2] = Default::default();
        for expanded in [false, true].into_iter().cycle().take(6) {
            rt.update(|s, tx| {
                s.event(Event::ToggleCollapse);
                tx.animated();
            });
            assert_eq!(rt.state.expanded(), expanded);
            let costs = &mut samples[usize::from(expanded)];
            for frame in 0..252 {
                rt.frame(dt);
                // Alternate the first painter so neither always gets a warm text atlas.
                for i in [frame % 2, 1 - frame % 2] {
                    let target = Target::new(&mut buffers[i], pixels.0, pixels.1);
                    let before = cpu_time();
                    let start = Instant::now();
                    paint_frame(&mut painters[i], rt.core_mut(), pixels, target).unwrap();
                    if frame < 108 {
                        costs[i].wall.push(start.elapsed());
                        costs[i].cpu += cpu_time() - before;
                    }
                }
                assert!(
                    buffers[0] == buffers[1],
                    "pixel mismatch at {pixels:?} frame {frame}"
                );
            }
        }
        for (expanded, costs) in [false, true].into_iter().zip(samples) {
            for (workers, mut cost) in [1, 4].into_iter().zip(costs) {
                cost.wall.sort_unstable();
                let n = cost.wall.len();
                println!(
                    "{pixels:?} expanded={expanded} threads={workers} cpu/frame={:?} wall_p95={:?}",
                    cost.cpu / n as u32,
                    cost.wall[(n * 95).div_ceil(100) - 1]
                );
            }
        }
    }
}
