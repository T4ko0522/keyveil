use keyveil_overlay::{OverlayState, Scene, ui::view};
use rune::{AppSpec, Color, Cx, El, col, row, spacer, text};

fn bar_preview(state: &OverlayState, cx: &mut Cx<OverlayState>) -> El {
    let bar = row()
        .w_full()
        .h(40.)
        .items_center()
        .px(18.)
        .fill(Color {
            r: 0.01,
            g: 0.21,
            b: 0.24,
            a: 1.,
        })
        .color(Color::WHITE)
        .child(text("01    02    03"))
        .child(spacer())
        .child(text("100%     13:36"));
    col()
        .w_full()
        .h_full()
        .fill(Color {
            r: 0.09,
            g: 0.57,
            b: 0.55,
            a: 1.,
        })
        .child(bar)
        .child(view(state, cx).pin(Some(0.), Some(0.), None, None))
}

fn long_command(s: &mut OverlayState) {
    s.scene = Scene::Agent;
    s.heading =
        Some("日本語の非常に長いモデル名とハーネス名、English model provider long heading".into());
    s.sources = Some(("Codex".into(), "OpenAI".into()));
    s.details = "模擬要求 · 認証と実行は行いません\n引数を表示\n/tmp".into();
    s.command = String::from("sudo -k -- /usr/bin/printf");
    for i in 0..30 {
        s.command
            .push_str(&format!(" \"日本語 English argument {i}\""));
    }
}

fn agent_preview(s: &mut OverlayState) {
    s.scene = Scene::Agent;
    s.sources = Some(("Codex".into(), "OpenAI".into()));
    s.heading = Some("GPT-5.5".into());
    s.details = "模擬要求 · 認証と実行は行いません\nメッセージを表示\n/tmp".into();
    s.command = r#"sudo -k -- /usr/bin/printf "hello" """#.into();
}

fn demo(s: &mut OverlayState, now: f64, tx: &mut rune::Tx) -> bool {
    use keyveil_overlay::Event;
    let now = keyveil_overlay::ui::live_time(s, now);
    if s.closed {
        return keyveil_overlay::ui::poll(s, now, tx);
    }
    let collapsed = s.collapsed;
    match s.scene {
        Scene::Touch if now >= 2.8 => agent_preview(s),
        Scene::Touch if now >= 1.8 => s.event(Event::TouchConfirmed),
        Scene::Agent if now >= 6.2 => {
            s.scene = Scene::Running;
            s.sources = None;
            s.heading = None;
            s.details.clear();
            s.command.clear();
            s.collapsed = false;
        }
        Scene::Agent if s.collapsed != (4.2..5.0).contains(&now) => s.event(Event::ToggleCollapse),
        Scene::Running if now >= 7.6 => s.scene = Scene::Success,
        _ => (),
    }
    if s.theme.animation {
        tx.animated();
    }
    tx.wake_after(std::time::Duration::ZERO);
    keyveil_overlay::ui::poll(s, now, tx) || s.collapsed != collapsed
}

fn preview_sources(s: &mut OverlayState, harness: &str, provider: &str) {
    s.scene = Scene::Agent;
    s.collapsed = true;
    s.sources = Some((harness.into(), provider.into()));
    s.heading = Some(provider.into());
}

fn waiting_overlay(name: &str) -> Result<OverlayState, String> {
    let mut state = OverlayState::new(Scene::Touch);
    match name {
        "agent" => agent_preview(&mut state),
        "touch" => (),
        _ => return Err("Usage: keyveil-preview --overlay agent|touch".into()),
    }
    Ok(state)
}

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1).peekable();
    let config = keyveil_core::Config::load().map_err(|e| e.to_string())?;
    if args.next_if(|arg| arg == "--overlay").is_some() {
        let name = args
            .next()
            .filter(|_| args.next().is_none())
            .unwrap_or_default();
        let mut state = waiting_overlay(&name)?;
        state.theme = config.theme;
        return keyveil_overlay::ui::launch(state, config.overlay.output, |overlay, app| {
            // The preview has no daemon lease loop to end the windowless app.
            std::thread::spawn(move || {
                loop {
                    let quit = app.clone();
                    overlay.update_if(move |state, _| {
                        if keyveil_overlay::ui::finished(state) {
                            quit.quit();
                        }
                        false
                    });
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            });
        });
    }
    let mut state = OverlayState::new(Scene::Touch);
    state.theme = config.theme;
    let size = keyveil_overlay::ui::overlay_size(&state.theme);
    let bar = args.next_if(|arg| arg == "--bar").is_some();
    let demo_mode = args.next_if(|arg| arg == "--demo").is_some();
    let args = args.collect::<Vec<_>>();
    let scripted = args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--snap" | "--frames" | "--at" | "--start"));
    let fonts = keyveil_overlay::ui::fonts().expect("configured font must be readable");
    rune::App::new(AppSpec::<OverlayState> {
        families: keyveil_overlay::ui::FONT_FAMILIES,
        fonts,
        poll: Some(if demo_mode {
            demo
        } else if scripted {
            keyveil_overlay::ui::poll
        } else {
            keyveil_overlay::ui::poll_live
        }),
        scenes: &[
            ("touch", |s| s.scene = Scene::Touch),
            ("check", |s| s.event(keyveil_overlay::Event::TouchConfirmed)),
            ("agent", agent_preview),
            ("codex", |s| preview_sources(s, "Codex", "OpenAI")),
            ("claude", |s| preview_sources(s, "Claude Code", "Anthropic")),
            ("gemini", |s| preview_sources(s, "Gemini CLI", "Google")),
            ("router", |s| preview_sources(s, "OpenCode", "OpenRouter")),
            ("ollama", |s| preview_sources(s, "OpenCode", "Ollama")),
            ("lmstudio", |s| preview_sources(s, "OpenCode", "LM Studio")),
            ("azure", |s| preview_sources(s, "OpenCode", "Azure")),
            ("deepseek", |s| preview_sources(s, "OpenCode", "DeepSeek")),
            ("secret", |s| {
                s.scene = Scene::Secret;
                s.secret = rune::SecretInput::new("preview-only");
            }),
            ("confirm", |s| s.scene = Scene::Confirm),
            ("collapsed", |s| {
                s.sources = Some(("Codex".into(), "OpenAI".into()));
                s.heading = Some("GPT-5.5".into());
                s.scene = Scene::Agent;
                s.collapsed = true;
            }),
            ("countdown", |s| s.scene = Scene::Countdown),
            ("running", |s| s.scene = Scene::Running),
            ("success", |s| s.scene = Scene::Success),
            ("error", |s| s.scene = Scene::Error),
            ("unknown", |s| s.scene = Scene::Unknown),
            ("long", long_command),
            ("expanded", |s| {
                long_command(s);
                s.command_open = true;
            }),
            ("english", |s| {
                s.scene = Scene::Agent;
                s.japanese = false;
            }),
        ],
        ..AppSpec::new(
            "Keyveil preview",
            if bar {
                (size.0.max(1024.), size.1)
            } else {
                size
            },
            || OverlayState::new(Scene::Touch),
            if bar { bar_preview } else { view },
        )
    })
    .with_state(state)
    .args(args)
    .run();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyveil_overlay::{Event, Touch};

    #[test]
    fn demo_starts_at_touch_even_after_slow_startup() {
        let mut state = OverlayState::new(Scene::Touch);
        demo(&mut state, 4., &mut rune::Tx::default());
        assert_eq!(state.scene, Scene::Touch);
        assert_eq!(state.touch, Touch::Waiting);
        demo(&mut state, 6., &mut rune::Tx::default());
        assert_eq!(state.touch, Touch::Confirmed);
    }

    #[test]
    fn overlay_waits_until_dismissed() {
        for (name, scene) in [("agent", Scene::Agent), ("touch", Scene::Touch)] {
            let mut state = waiting_overlay(name).unwrap();
            state.tick(0.);
            state.tick(600.);
            assert_eq!(state.scene, scene);
            assert_eq!(state.touch, Touch::Waiting);
            assert!(!state.closed);
            if scene == Scene::Agent {
                assert!(state.sources.is_some());
                assert!(!state.command.is_empty());
            }
            state.event(Event::Close);
            assert!(state.closed);
        }
        assert!(waiting_overlay("demo").is_err());
    }

    #[test]
    fn command_corner_stays_dark_during_panel_expansion() {
        // Rune falls back to CPU without an adapter. Reproducing #18 requires a GPU.
        let mut state = waiting_overlay("agent").unwrap();
        state.collapsed = true;
        let size = keyveil_overlay::ui::overlay_size(&state.theme);
        let (tx, rx) = std::sync::mpsc::channel();
        rune::App::new(AppSpec {
            poll: Some(|s: &mut OverlayState, now, tx| {
                let expand = s.collapsed && now >= 0.75;
                if expand {
                    tx.animated();
                    s.event(Event::ToggleCollapse);
                }
                keyveil_overlay::ui::poll(s, now, tx) || expand
            }),
            ..AppSpec::new("Expansion", size, || OverlayState::new(Scene::Agent), view)
        })
        .with_state(state)
        .args(["--start", "0.75", "--frames", "36", "--scale", "2"].map(String::from))
        .on_captured_frame(move |frame| {
            // The top 10 points of the block contain only the rounded background.
            let peak = frame
                .rgba
                .chunks_exact(frame.width as usize * 4)
                .skip(105 * 2)
                .take(10 * 2)
                .flat_map(|row| row[36 * 2 * 4..76 * 2 * 4].as_chunks::<4>().0)
                .flat_map(|p| p[..3].iter().copied())
                .max()
                .unwrap();
            tx.send(peak).unwrap();
            Ok(())
        })
        .try_run()
        .unwrap();
        let peaks: Vec<_> = rx.try_iter().collect();
        assert_eq!(peaks.len(), 36);
        assert!(peaks.iter().all(|&v| v <= 32), "{peaks:?}");
        assert!(peaks.iter().any(|&v| (1..32).contains(&v)), "{peaks:?}");
        assert_eq!(peaks.last(), Some(&32));
    }
}
