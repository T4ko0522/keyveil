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
    if s.closed {
        return false;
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

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let bar = args.next_if(|arg| arg == "--bar").is_some();
    let demo_mode = args.next_if(|arg| arg == "--demo").is_some();
    let fonts = keyveil_overlay::ui::fonts().expect("configured font must be readable");
    rune::App::new(AppSpec::<OverlayState> {
        families: keyveil_overlay::ui::FONT_FAMILIES,
        fonts,
        poll: Some(if demo_mode {
            demo
        } else {
            keyveil_overlay::ui::poll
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
                (1024., keyveil_overlay::ui::OVERLAY_SIZE.1)
            } else {
                keyveil_overlay::ui::OVERLAY_SIZE
            },
            || OverlayState::new(Scene::Touch),
            if bar { bar_preview } else { view },
        )
    })
    .args(args)
    .run();
}
