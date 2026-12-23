//! Native presentation probe. This example has no daemon or command execution path.
use keyveil_overlay::{OverlayState, Scene, ui};
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

static GPU_STARTS: AtomicUsize = AtomicUsize::new(0);

fn observe(panel: ui::Panel, app: rune::AppHandle<OverlayState>, first: bool) {
    panel.clone().update(move |state, tx| {
        let visible = ui::command_visible(state);
        tx.after_presented::<OverlayState>(move |state, outcome, _| {
            if state.hidden
                || state.closed
                || !matches!(outcome, ui::PresentedOutcome::Presented(Some(_)))
            {
                return app.quit();
            }
            if first {
                println!("presented {}", GPU_STARTS.load(Ordering::Relaxed));
            }
            if visible && ui::command_visible(state) {
                println!("command {}", GPU_STARTS.load(Ordering::Relaxed));
                app.quit();
            } else {
                observe(panel, app, false);
            }
        });
    });
}

fn main() -> Result<(), String> {
    if std::env::args().nth(1).as_deref() == Some("--child") {
        rune::on_gpu(|event| {
            if event == rune::GpuEvent::Starting {
                GPU_STARTS.fetch_add(1, Ordering::Relaxed);
            }
        });
        let mut state = OverlayState::new(Scene::Agent);
        state.heading = Some("表示時間の計測".into());
        state.details = "模擬要求 · 認証と実行は行いません".into();
        state.command = "printf preview".into();
        return ui::launch(state, Default::default(), |overlay, app| {
            let quit = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(5));
                quit.quit();
            });
            observe(overlay, app, true);
        });
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    for _ in 0..3 {
        let start = Instant::now();
        let mut child = Command::new(&exe)
            .arg("--child")
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let first = lines.next().transpose().map_err(|e| e.to_string())?;
        let elapsed = start.elapsed();
        let command = lines.next().transpose().map_err(|e| e.to_string())?;
        let visible = start.elapsed();
        let status = child.wait().map_err(|e| e.to_string())?;
        if !status.success() || first.is_none() || command.is_none() {
            return Err("no timestamped presentation".into());
        }
        if first.as_deref() != Some("presented 0") || command.as_deref() != Some("command 0") {
            return Err(format!("unexpected GPU start: {first:?}, {command:?}"));
        }
        println!(
            "spawn to presentation: {:.3} ms, command: {:.3} ms",
            elapsed.as_secs_f64() * 1000.,
            visible.as_secs_f64() * 1000.
        );
    }
    Ok(())
}
