use crate::*;
mod brands;
mod style;
pub use rune::PresentedOutcome;
use rune::{Color, Cx, El, col, el, row, text};
use style::*;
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

fn monochrome(color: Color) -> Color {
    let gray = color.luminance();
    Color {
        r: gray,
        g: gray,
        b: gray,
        a: color.a,
    }
}

fn command_spans(command: &str) -> std::rc::Rc<[rune::Span]> {
    use rune_kit_core::syntax::{Highlighter, SyntaxTheme};
    let mut spans =
        Highlighter::builtin().shared_spans(Some("bash"), command, &SyntaxTheme::neutral(true), 0);
    for span in std::rc::Rc::make_mut(&mut spans) {
        span.color = span.color.map(monochrome);
    }
    spans
}

fn command_block(s: &OverlayState, animate: bool) -> (El, f32) {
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
        .fill(Color::srgb(0x202020))
        .color(Color::WHITE)
        .child(if expanded {
            region.hit().scroll(rune::ScrollSpec::default())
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
        block = block.child(control(
            el().key(icon.name)
                .label(label)
                .size(32., 28.)
                .radius(10.)
                .center()
                .fill(Color::srgb(0x363636))
                .child(rune::icon(icon, 18.).color(accent(s).mix(Color::WHITE, 0.3)))
                .on_press(|s: &mut OverlayState| s.command_open = !s.command_open),
            animate,
        ));
    }
    (block, height)
}

pub fn view(s: &OverlayState, cx: &mut Cx<OverlayState>) -> El {
    if s.closed {
        return el();
    }
    let [r, g, b, a] = s.theme.background;
    let bg = Color { r, g, b, a };
    let animate = s.theme.animation && !cx.system_reduced_motion();
    let tint = accent(s).mix(Color::WHITE, 0.30);
    let [r, g, b, a] = s.theme.foreground;
    let fg = monochrome(Color { r, g, b, a });
    let button = |label, action: fn(&mut OverlayState)| {
        let color = match label {
            "×" => Color::srgb(0xff5263),
            "+" | "^" => tint,
            _ => fg,
        };
        let button = el()
            .key(label)
            .size(32., 32.)
            .center()
            .color(color)
            .child(
                text(label)
                    .color(color)
                    .font(rune::TextStyle::new(17., 500.)),
            )
            .on_press(action);
        control(button, animate)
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
        status_icon(s, accent(s), animate)
    };
    let delay = if animate { 0.06 } else { 0. };
    // Keep the right-side controls hidden until the panel has room for them.
    let edge_delay = if animate { 0.18 } else { 0. };
    let enter = rune::Curve::tween(0.16, rune::Easing::EASE_OUT);
    let mut header = row()
        .key("header")
        .items_center()
        .w_full()
        .gap(12.)
        .child(leading)
        .child(
            row().key("heading").grow(1.).min_w(0.).child(
                text(heading)
                    .color(fg)
                    .font(rune::TextStyle::new(16., 500.))
                    .key(format!("heading-{:?}-{:?}", s.scene, s.touch))
                    .transition_motion(enter, rune::Curve::tween(0.09, rune::Easing::EASE_OUT))
                    .grow(1.)
                    .min_w(0.)
                    .truncate(),
            ),
        );
    if !s.details.is_empty() && !s.collapsed {
        header = header.child(
            button("+", |s| s.details_open = !s.details_open)
                .enter_delay(edge_delay)
                .transition_motion(enter, rune::Anim::INSTANT),
        );
    }
    header = header
        .child(button("^", |s| s.event(Event::ToggleCollapse)))
        .child(button("×", |s| s.event(Event::Close)));
    let code = (!s.collapsed && !s.command.is_empty()).then(|| command_block(s, animate));
    let height = if s.collapsed {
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
    };
    let mut body = col()
        .key("body")
        .clip_soft(0.)
        .w(width)
        .h(height)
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
        // Wayland delivers Escape to the focused surface even if no field has focus.
        .on_escape(|s: &mut OverlayState, _| s.event(Event::Close));
    if !s.collapsed {
        if !s.details.is_empty() {
            let content = text(s.details.clone())
                .color(fg.alpha(fg.a * 0.8))
                .key("details-text")
                .w_full()
                .wrap();
            let region = col()
                .key("details")
                .enter_delay(delay)
                .transition_motion(enter, rune::Anim::INSTANT)
                .w_full()
                .h(if code.is_some() { 80. } else { 104. })
                .child(content);
            body = body.child(if s.details_open {
                region.hit().scroll(rune::ScrollSpec::default())
            } else {
                region.clip_soft(0.)
            });
        }
        if let Some((block, _)) = code {
            body = body.child(
                block
                    .key("command-block")
                    .enter_delay(edge_delay)
                    .transition_motion(enter, rune::Anim::INSTANT),
            );
        }
        if s.scene == Scene::Running {
            body = body.child(text(format!("{:.1}s", s.elapsed_seconds)).color(fg));
        }
        if s.scene == Scene::Countdown {
            body = body.child(text(format!("{}", s.countdown)).color(fg));
        }
        if s.scene == Scene::Secret {
            body = body.child(
                el().instant_changes()
                    .w_full()
                    .h(48.)
                    .padding(8.)
                    .radius(10.)
                    .fill(Color::srgb(if s.focused { 0x363636 } else { 0x202020 }))
                    .child(
                        rune::secret_input(&s.secret, rune::TextStyle::new(16., 400.))
                            .key("secret")
                            .hit()
                            .w_full()
                            .h(32.)
                            .on_secret_edit(|s: &mut OverlayState| &mut s.secret),
                    ),
            );
        }
        if s.scene == Scene::Confirm {
            body = body.child(
                row()
                    .gap(12.)
                    .child(button("OK", |s| s.event(Event::Close)))
                    .child(button("×", |s| s.event(Event::Close))),
            );
        }
    }
    let mut card = col().w(width).h(height).child(body);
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
    let card = if animate {
        panel(card, s, height)
    } else {
        card.instant_changes()
    };
    col().w_full().h_full().child(
        row()
            .w_full()
            .child(rune::spacer())
            .child(card)
            .child(rune::spacer()),
    )
}
/// Configure keyboard input for the initial scene without reserving screen space.
/// Showing requires a display lease from the caller.
pub fn overlay_spec(scene: Scene) -> rune::OverlaySpec<OverlayState> {
    rune::OverlaySpec::new("Keyveil", OVERLAY_SIZE, view)
        .edge(rune::ScreenEdge::Top)
        .margin(0.)
        .wayland_layer(rune::WaylandLayer::Overlay)
        .exclusive_zone(rune::ExclusiveZone::Ignore)
        .options(rune::OverlayOptions {
            input: rune::OverlayInput::Regions,
            // Prepare the surface before show so Rune can apply release_keys before mapping.
            prewarm: true,
            keys: match scene {
                Scene::Touch | Scene::Agent | Scene::Secret | Scene::Confirm => {
                    rune::KeyPolicy::OnDemand
                }
                _ => rune::KeyPolicy::None,
            },
            follow_pointer: false,
            ..Default::default()
        })
}
fn show_unfocused(overlay: &rune::OverlayHandle<OverlayState>) {
    overlay.show();
    // Niri may focus an OnDemand layer at map time. Enable it only after mapping.
    overlay.release_keys();
    let handle = overlay.clone();
    overlay.after_presented(move |state, outcome, _| {
        if outcome.is_presented() && !state.closed {
            handle.request_keys();
        }
    });
}

mod outputs;

fn output_target(output: Option<&str>, displays: &[rune::Display]) -> rune::DisplayTarget {
    output
        .and_then(|name| displays.iter().find(|d| d.name.as_deref() == Some(name)))
        .and_then(|d| d.id.clone())
        .map(rune::DisplayTarget::Id)
        .unwrap_or_default()
}

/// The caller owns the lease and must close the handle on revocation.
pub fn launch(
    state: OverlayState,
    output: Option<String>,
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
    rune::try_run_windows_with_args(Default::default(), [], move |displays| {
        let mut app = rune::App::new(spec).windowless();
        let mut panel = overlay_spec(state.scene);
        panel.options.display = output_target(output.as_deref(), displays);
        let target = panel.options.display.clone();
        let overlay = app.overlay(panel, state);
        app = app.on_displays(outputs::watch(overlay.clone(), target, move |displays| {
            output_target(output.as_deref(), displays)
        }));
        on_ready(overlay.clone(), app.handle());
        show_unfocused(&overlay);
        [rune::WindowSpec::from_app("keyveil", app)]
    })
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
pub fn poll(s: &mut OverlayState, now: f64, tx: &mut rune::Tx) -> bool {
    if s.closed {
        return false;
    }
    let changed = s.scene != s.last_scene;
    let entering = s.theme.animation && s.last_tick < ENTER;
    let touching = s.scene == Scene::Touch && s.touch == Touch::Confirmed && s.touch_progress < 1.;
    if s.theme.animation && (changed || touching) {
        tx.animated();
    }
    // The compositor can run the waiting pulse without polling the view.
    if touching && s.touch_progress == 0. && now - s.last_tick > 0.32 {
        s.last_tick = now;
    }
    s.tick(now);
    let timed = matches!(s.scene, Scene::Countdown | Scene::Running | Scene::Success);
    if !s.closed && (entering || touching || timed) {
        tx.wake_after(std::time::Duration::ZERO);
    }
    changed || entering || touching || timed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_matches_connector_and_falls_back_to_compositor() {
        let id = rune::DisplayId::from_raw(7);
        let displays = [rune::Display {
            id: Some(id.clone()),
            name: Some("DP-1".into()),
            primary: false,
            position: (0, 0),
            size: (1920, 1080),
            scale: 1.,
        }];
        assert_eq!(
            output_target(Some("DP-1"), &displays),
            rune::DisplayTarget::Id(id)
        );
        for name in [None, Some("DP-10")] {
            assert_eq!(output_target(name, &displays), rune::DisplayTarget::Primary);
        }
        assert_eq!(
            output_target(Some("DP-1"), &[]),
            rune::DisplayTarget::Primary
        );
    }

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
                if let Some(color) = span.color {
                    assert_eq!(color.r, color.g);
                    assert_eq!(color.g, color.b);
                }
                assert!(
                    command
                        .get(span.start as usize..span.end as usize)
                        .is_some()
                );
            }
        }
    }
}

#[cfg(test)]
mod motion_tests {
    use super::*;
    #[test]
    fn eased_reveal_and_exit() {
        let mut s = OverlayState::new(Scene::Success);
        assert_eq!(reveal(&s), 0.);
        s.tick(0.19);
        assert!(reveal(&s) > 0.8);
        s.tick(0.38);
        assert_eq!(reveal(&s), 1.);
        s.tick(1.39);
        assert!(reveal(&s) > 0.5 && reveal(&s) < 1.);
        s.theme.animation = false;
        assert_eq!(reveal(&s), 1.);
    }
}
