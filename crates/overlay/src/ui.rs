use crate::*;
mod brands;
pub use rune::PresentedOutcome;
use rune::{Color, Cx, El, col, el, row, text};
const EXPANDED_WIDTH: f32 = 604.;
const EXPANDED_LIP: f32 = 20.;
pub const OVERLAY_SIZE: (f32, f32) = (EXPANDED_WIDTH + 2. * EXPANDED_LIP, 328.);

static COMMAND_DOWN: rune::Icon = rune::Icon {
    name: "command-down",
    view: 20.,
    body: r#"<path d="M4 7L10 13L16 7" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static COMMAND_UP: rune::Icon = rune::Icon {
    name: "command-up",
    view: 20.,
    body: r#"<path d="M4 13L10 7L16 13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

fn command_spans(command: &str) -> std::rc::Rc<[rune::Span]> {
    use rune_kit_core::syntax::{Highlighter, SyntaxTheme};
    Highlighter::builtin().shared_spans(Some("bash"), command, &SyntaxTheme::neutral(true), 0)
}

fn command_block(s: &OverlayState) -> (El, f32) {
    // Leave space for the inline control and count non-ASCII as two columns.
    let mut columns = 0;
    let cut = s.command.char_indices().find(|(_, c)| {
        columns += if c.is_ascii() { 1 } else { 2 };
        columns > 48 || *c == '\n'
    });
    let expanded = cut.is_some() && s.command_open;
    let shown = match cut {
        Some((end, _)) if !expanded => format!("{}…", &s.command[..end]),
        _ => s.command.clone(),
    };
    let height = if expanded { 144. } else { 48. };
    let spans = command_spans(&shown);
    let content = rune::rich_shared(shown, spans)
        .font(rune::TextStyle::new(13., 400.).lh(20.).mono())
        .w_full()
        .wrap_anywhere();
    let region = col().key("command").grow(1.).h(height - 24.).child(content);
    let mut block = row()
        .w_full()
        .h(height)
        .px(14.)
        .py(10.)
        .gap(12.)
        .radius(12.)
        .fill(Color {
            r: 0.014,
            g: 0.018,
            b: 0.024,
            a: 1.,
        })
        .color(Color::WHITE)
        .child(if expanded {
            region.scroll(rune::ScrollSpec::default())
        } else {
            region.center()
        });
    if cut.is_some() {
        let label = match (s.japanese, expanded) {
            (true, false) => "展開",
            (true, true) => "縮小",
            (false, false) => "Expand",
            (false, true) => "Collapse",
        };
        let icon = if expanded { &COMMAND_UP } else { &COMMAND_DOWN };
        block = block.child(
            el().key(icon.name)
                .label(label)
                .size(32., 28.)
                .radius(10.)
                .center()
                .fill(Color {
                    r: 0.045,
                    g: 0.065,
                    b: 0.085,
                    a: 1.,
                })
                .child(rune::icon(icon, 18.))
                .on_press(|s: &mut OverlayState| s.command_open = !s.command_open),
        );
    }
    (block, height)
}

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
            .center()
            .child(text(label))
            .on_press(action)
    };
    let compact = s.collapsed || matches!(s.scene, Scene::Touch | Scene::Success | Scene::Running);
    let width = if compact { 380. } else { EXPANDED_WIDTH };
    let raw_heading = s.heading.as_deref().unwrap_or(s.label());
    let limit = if compact { 12 } else { 20 };
    let heading = if raw_heading.chars().count() > limit {
        format!("{}…", raw_heading.chars().take(limit).collect::<String>())
    } else {
        raw_heading.to_string()
    };
    let leading = if let Some((harness, provider)) = &s.sources {
        brands::logos(harness, provider)
    } else {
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
            )
    };
    let mut header = row()
        .items_center()
        .w_full()
        .gap(12.)
        .child(leading)
        .child(text(heading).key("heading").grow(1.).min_w(0.).truncate());
    if !s.details.is_empty() && !s.collapsed {
        header = header.child(button("+", |s| s.details_open = !s.details_open));
    }
    header = header
        .child(button("^", |s| s.event(Event::ToggleCollapse)))
        .child(button("×", |s| s.event(Event::Close)));
    let code = (!s.collapsed && !s.command.is_empty()).then(|| command_block(s));
    let mut card = col()
        .w(width)
        .h(if s.collapsed {
            44.
        } else if let Some((_, height)) = &code {
            68. + height + if s.details.is_empty() { 0. } else { 92. }
        } else if s.scene == Scene::Secret || s.scene == Scene::Confirm {
            116.
        } else if s.details.is_empty() {
            if matches!(s.scene, Scene::Running | Scene::Countdown) {
                84.
            } else {
                44.
            }
        } else {
            172.
        })
        .px(20.)
        .pt(4.)
        .gap(12.)
        .corners([0., 0., s.theme.radius, s.theme.radius])
        .shadow(
            5.,
            8.,
            Color {
                r: 0.,
                g: 0.,
                b: 0.,
                a: 0.32,
            },
        )
        .fill(bg)
        .color(fg)
        .child(header)
        .on_focus_within_change(|s: &mut OverlayState, within, _| s.focused = within)
        .on_escape(|s: &mut OverlayState, _| s.event(Event::Escape));
    if !s.collapsed {
        if !s.details.is_empty() {
            let content = text(s.details.clone()).key("details-text").w_full().wrap();
            let region = col()
                .key("details")
                .w_full()
                .h(if code.is_some() { 80. } else { 104. })
                .child(content);
            card = card.child(if s.details_open {
                region.scroll(rune::ScrollSpec::default())
            } else {
                region.clip_soft(0.)
            });
        }
        if let Some((block, _)) = code {
            card = card.child(block);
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
    // The two inward curves join the panel to the display edge.
    let lip = s.theme.radius.min(if compact { 8. } else { EXPANDED_LIP });
    if lip > 0. {
        card = card
            .child(
                rune::icon(&LEFT_LIP, lip)
                    .color(bg)
                    .pin(Some(-lip), Some(0.), None, None),
            )
            .child(
                rune::icon(&RIGHT_LIP, lip)
                    .color(bg)
                    .pin(None, Some(0.), Some(-lip), None),
            );
    }
    if s.theme.animation {
        card = card.motion(rune::tok::motion::SNAPPY);
    }
    col().w_full().h_full().child(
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
    rune::OverlaySpec::new("Keyveil", OVERLAY_SIZE, view)
        .edge(rune::ScreenEdge::Top)
        .margin(0.)
        .wayland_layer(rune::WaylandLayer::Overlay)
        .exclusive_zone(rune::ExclusiveZone::Ignore)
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
        OVERLAY_SIZE,
        || OverlayState::new(Scene::Touch),
        view,
    );
    spec.poll = Some(poll);
    spec.fonts = fonts()?;
    spec.families = FONT_FAMILIES;
    let mut app = rune::App::new(spec).args(Vec::<String>::new()).windowless();
    let overlay = app.overlay(overlay_spec(), state);
    on_ready(overlay.clone(), app.handle());
    overlay.show();
    app.try_run()
}
static LEFT_LIP: rune::Icon = rune::Icon {
    name: "keyveil-left-lip",
    view: 8.,
    body: r#"<path d="M0 0H8V8Q8 0 0 0" fill="currentColor"/>"#,
};
static RIGHT_LIP: rune::Icon = rune::Icon {
    name: "keyveil-right-lip",
    view: 8.,
    body: r#"<path d="M8 0H0V8Q0 0 8 0" fill="currentColor"/>"#,
};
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
pub const FONT_FAMILIES: (&str, &str) = ("LINE Seed JP_OTF", "PlemolJP");

pub fn fonts() -> Result<&'static [&'static [u8]], String> {
    let mut fonts = Vec::new();
    for key in ["KEYVEIL_FONT", "KEYVEIL_CODE_FONT"] {
        if let Some(path) = std::env::var_os(key) {
            let bytes = std::fs::read(path).map_err(|_| format!("cannot read {key}"))?;
            fonts.push(bytes.leak() as &'static [u8]);
        }
    }
    Ok(fonts.leak())
}
pub fn poll(s: &mut OverlayState, now: f64, _: &mut rune::Tx) -> bool {
    let was_closed = s.closed;
    s.tick(now);
    (matches!(s.scene, Scene::Countdown | Scene::Running | Scene::Success)
        || (s.touch == Touch::Confirmed && s.touch_progress < 1.))
        && (!s.closed || s.closed != was_closed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_colors_are_valid_for_full_and_abbreviated_utf8_commands() {
        for command in [
            r#"sudo -k -- printf "日本語" """#,
            "sudo -k -- printf \"日本…",
        ] {
            let spans = command_spans(command);
            assert!(spans.iter().any(|span| span.color.is_some()
                && command[span.start as usize..span.end as usize].contains('日')));
            for span in spans.iter() {
                assert!(
                    command
                        .get(span.start as usize..span.end as usize)
                        .is_some()
                );
            }
        }
    }
}
