//! Native presentation probe. This example has no daemon or command execution path.
use keyveil_overlay::{OverlayState, Scene, ui};
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn main() -> Result<(), String> {
    if std::env::args().nth(1).as_deref() == Some("--child") {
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
            let next = overlay.clone();
            overlay.update(move |_, _| {
                next.after_presented(move |state, outcome, _| {
                    if !state.hidden
                        && !state.closed
                        && matches!(outcome, ui::PresentedOutcome::Presented(Some(_)))
                    {
                        println!("presented");
                    }
                    app.quit();
                });
            });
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
        let mut line = String::new();
        let read = BufReader::new(child.stdout.take().unwrap()).read_line(&mut line);
        let elapsed = start.elapsed();
        let status = child.wait().map_err(|e| e.to_string())?;
        if read.is_err() || !status.success() || line.trim() != "presented" {
            return Err("no timestamped presentation".into());
        }
        println!(
            "spawn to presentation notification: {:.3} ms",
            elapsed.as_secs_f64() * 1000.
        );
    }
    Ok(())
}
