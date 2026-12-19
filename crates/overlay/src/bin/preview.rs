use keyveil_overlay::{OverlayState, Scene, ui::view};
use rune::AppSpec;
fn main() {
    let fonts = keyveil_overlay::ui::fonts().expect("configured font must be readable");
    rune::run(AppSpec::<OverlayState> {
        families: ("Noto Sans CJK JP", "monospace"),
        fonts,
        poll: Some(keyveil_overlay::ui::poll),
        scenes: &[
            ("touch", |s| s.scene = Scene::Touch),
            ("check", |s| s.event(keyveil_overlay::Event::TouchConfirmed)),
            ("agent", |s| {
                s.scene = Scene::Agent;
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
            (620., 240.),
            || OverlayState::new(Scene::Touch),
            view,
        )
    });
}
