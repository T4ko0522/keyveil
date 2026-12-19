use crate::*;
pub use rune::PresentedOutcome;
use rune::{Color, Cx, El, col, el, row, text};
pub fn view(s: &OverlayState, _: &mut Cx<OverlayState>) -> El {
    if s.closed {
        return el();
    }
    let [r, g, b, a] = s.theme.background;
    let bg = Color { r, g, b, a };
    let [r, g, b, a] = s.theme.foreground;
    let fg = Color { r, g, b, a };
    let button = |label, action: fn(&mut OverlayState)| {
        el().key(label)
            .size(32., 32.)
            .child(text(label))
            .on_press(action)
    };
    let compact = s.collapsed || matches!(s.scene, Scene::Touch | Scene::Success | Scene::Running);
    let width = if compact { 380. } else { 604. };
    let raw_heading = s.heading.as_deref().unwrap_or(s.label());
    let limit = if compact { 12 } else { 20 };
    let heading = if raw_heading.chars().count() > limit {
        format!("{}…", raw_heading.chars().take(limit).collect::<String>())
    } else {
        raw_heading.to_string()
    };
    let mut header = row()
        .w_full()
        .gap(12.)
        .child(
            el().size(24., 24.)
                .child(
                    rune::icon(&FINGERPRINT, 24.)
                        .key("fingerprint")
                        .opacity(1. - s.touch_progress)
                        .pin(Some(0.), Some(0.), None, None),
                )
                .child(
                    rune::icon(&CHECK, 24.)
                        .key("check")
                        .opacity(s.touch_progress)
                        .pin(Some(0.), Some(0.), None, None),
                ),
        )
        .child(text(heading).w(width
            - if !s.details.is_empty() && !s.collapsed {
                212.
            } else {
                168.
            }))
        .child(rune::spacer());
    if !s.details.is_empty() && !s.collapsed {
        header = header.child(button("+", |s| s.details_open = !s.details_open));
    }
    header = header
        .child(button("^", |s| s.event(Event::ToggleCollapse)))
        .child(button("×", |s| s.event(Event::Close)));
    let mut card = col()
        .w(width)
        .h(if s.collapsed {
            72.
        } else if s.scene == Scene::Secret || s.scene == Scene::Confirm {
            160.
        } else if s.details.is_empty() {
            90.
        } else {
            180.
        })
        .padding(20.)
        .gap(12.)
        .radius(s.theme.radius)
        .fill(bg)
        .color(fg)
        .child(header)
        .on_focus_within_change(|s: &mut OverlayState, within, _| s.focused = within)
        .on_escape(|s: &mut OverlayState, _| s.event(Event::Escape));
    if !s.collapsed {
        if !s.details.is_empty() {
            let content = text(s.details.clone()).key("details-text").w_full().wrap();
            let region = col().key("details").w_full().h(104.).child(content);
            card = card.child(if s.details_open {
                region.scroll(rune::ScrollSpec::default())
            } else {
                region
            });
        }
        if s.scene == Scene::Running {
            card = card.child(text(format!("{:.1}s", s.elapsed_seconds)));
        }
        if s.scene == Scene::Countdown {
            card = card.child(text(format!("{}", s.countdown)));
        }
        if s.scene == Scene::Secret {
            card = card.child(
                el().w_full()
                    .h(48.)
                    .padding(8.)
                    .radius(10.)
                    .fill(Color {
                        r: 0.1,
                        g: 0.12,
                        b: 0.15,
                        a: 1.,
                    })
                    .child(
                        rune::secret_input(&s.secret, rune::TextStyle::new(16., 400.))
                            .key("secret")
                            .w_full()
                            .h(32.)
                            .on_secret_edit(|s: &mut OverlayState| &mut s.secret),
                    ),
            );
        }
        if s.scene == Scene::Confirm {
            card = card.child(
                row()
                    .gap(12.)
                    .child(button("OK", |s| s.event(Event::Close)))
                    .child(button("×", |s| s.event(Event::Close))),
            );
        }
    }
    if s.theme.animation {
        card = card.motion(rune::tok::motion::SNAPPY);
    }
    col().w_full().h_full().padding(8.).child(
        row()
            .w_full()
            .child(rune::spacer())
            .child(card)
            .child(rune::spacer()),
    )
}
/// Configure an overlay without acquiring focus or reserving screen space.
/// Showing requires a display lease from the caller.
pub fn overlay_spec() -> rune::OverlaySpec<OverlayState> {
    rune::OverlaySpec::new("Keyveil", (620., 240.), view)
        .edge(rune::ScreenEdge::Top)
        .margin(12.)
        .options(rune::OverlayOptions {
            input: rune::OverlayInput::Regions,
            keys: rune::KeyPolicy::OnDemand,
            follow_pointer: false,
            ..Default::default()
        })
}
/// The caller owns the lease and must close the handle on revocation.
pub fn launch(
    state: OverlayState,
    on_ready: impl FnOnce(rune::OverlayHandle<OverlayState>, rune::AppHandle<OverlayState>) + 'static,
) -> Result<(), String> {
    let mut spec = rune::AppSpec::new(
        "Keyveil",
        (620., 240.),
        || OverlayState::new(Scene::Touch),
        view,
    );
    spec.poll = Some(poll);
    spec.fonts = fonts()?;
    spec.families = ("Noto Sans CJK JP", "monospace");
    let mut app = rune::App::new(spec).args(Vec::<String>::new()).windowless();
    let overlay = app.overlay(overlay_spec(), state);
    on_ready(overlay.clone(), app.handle());
    overlay.show();
    app.try_run()
}
static FINGERPRINT: rune::Icon = rune::Icon {
    name: "keyveil-fingerprint",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M4 9C4 0 20 0 20 9M2 13C2 4 6 2 12 2M6 17V10C6 2 18 2 18 10V16M9 20V10C9 6 15 6 15 10V18M12 10V22M3 16V10M21 12V16"/></g>"#,
};
static CHECK: rune::Icon = rune::Icon {
    name: "keyveil-check",
    view: 24.,
    body: r#"<path d="M4 12L9 17L20 6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};
pub fn fonts() -> Result<&'static [&'static [u8]], String> {
    if let Some(path) = std::env::var_os("KEYVEIL_FONT") {
        let bytes = std::fs::read(path).map_err(|_| "cannot read configured font".to_string())?;
        Ok(Box::leak(
            vec![Box::leak(bytes.into_boxed_slice()) as &'static [u8]].into_boxed_slice(),
        ))
    } else {
        Ok(&[])
    }
}
pub fn poll(s: &mut OverlayState, now: f64, _: &mut rune::Tx) -> bool {
    let was_closed = s.closed;
    s.tick(now);
    (matches!(s.scene, Scene::Countdown | Scene::Running | Scene::Success)
        || (s.touch == Touch::Confirmed && s.touch_progress < 1.))
        && (!s.closed || s.closed != was_closed)
}
