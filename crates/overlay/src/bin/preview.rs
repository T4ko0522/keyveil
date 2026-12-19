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

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let bar = args.next_if(|arg| arg == "--bar").is_some();
    let fonts = keyveil_overlay::ui::fonts().expect("configured font must be readable");
    rune::App::new(AppSpec::<OverlayState> {
        families: keyveil_overlay::ui::FONT_FAMILIES,
        fonts,
        poll: Some(keyveil_overlay::ui::poll),
        scenes: &[
            ("touch", |s| s.scene = Scene::Touch),
            ("check", |s| s.event(keyveil_overlay::Event::TouchConfirmed)),
            ("agent", |s| {
                s.scene = Scene::Agent;
                s.sources = Some(("Codex".into(), "OpenAI".into()));
                s.heading = Some("GPT-5.5".into());
                s.details =
                    "/usr/bin/printf  [\"hello\", \"\"]\n/tmp\n模擬要求 · 認証と実行は行いません"
                        .into();
            }),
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
            ("long", |s| {
                s.scene = Scene::Agent;
                s.heading = Some(
                    "日本語の非常に長いモデル名とハーネス名、English model provider long heading"
                        .into(),
                );
                s.details_open = true;
                s.details = (0..30)
                    .map(|i| {
                        format!("argument[{i}] = \"日本語 English long argument with spaces\"\n")
                    })
                    .collect();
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
