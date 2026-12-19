use crate::*;
mod brands;
mod drag;
pub(crate) mod keyboard;
mod style;
mod waiting;
pub use rune::PresentedOutcome;
use rune::{Color, Cx, El, col, el, row, text};
use style::*;
const EXPANDED_LIP: f32 = 20.;
pub const OVERLAY_SIZE: (f32, f32) = (Theme::DEFAULT_WIDTH + 2. * EXPANDED_LIP, 328.);
pub fn overlay_size(theme: &Theme) -> (f32, f32) {
    (theme.width + 2. * EXPANDED_LIP, OVERLAY_SIZE.1)
}

static COPY: rune::Icon = rune::Icon {
    name: "command-copy",
    view: 20.,
    body: r#"<path d="M7 6V4Q7 2 9 2H16Q18 2 18 4V11Q18 13 16 13H14M4 7H11Q13 7 13 9V16Q13 18 11 18H4Q2 18 2 16V9Q2 7 4 7Z" fill="none" stroke="currentColor" stroke-width="1.5"/>"#,
};

fn command_chevron(size: f32, expanded: bool, color: Color) -> El {
    let (edge, tip) = if expanded { (0.65, 0.35) } else { (0.35, 0.65) };
    let points = vec![
        [size * 0.2, size * edge],
        [size * 0.5, size * tip],
        [size * 0.8, size * edge],
    ];
    rune::canvas(rune::Shape::new().stroke(points, size * 0.1, color))
        .size(size, size)
        .key("command-chevron")
}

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
    Highlighter::builtin().shared_spans(Some("bash"), command, &SyntaxTheme::neutral(true), 0)
}

fn highlighted(shown: &str, warnings: &[std::ops::Range<usize>]) -> std::rc::Rc<[rune::Span]> {
    let spans = command_spans(shown);
    if warnings.is_empty() {
        return spans;
    }
    // Syntax highlighting may merge adjacent quoted arguments into one span.
    let mut result = Vec::new();
    for original in spans.iter() {
        let mut part = original.clone();
        let first = warnings.partition_point(|range| range.end <= part.start as usize);
        for range in &warnings[first..] {
            if range.start >= original.end as usize {
                break;
            }
            if part.start < range.start as u32 {
                result.push(rune::Span {
                    end: range.start as u32,
                    ..part.clone()
                });
                part.start = range.start as u32;
            }
            let end = original.end.min(range.end as u32);
            result.push(rune::Span {
                end,
                color: Some(Color::srgb(0xff9266)),
                weight: Some(650.),
                ..part.clone()
            });
            part.start = end;
        }
        if part.start < original.end {
            result.push(part);
        }
    }
    result.into()
}

fn command_block(
    s: &OverlayState,
    animate: bool,
    body_font: rune::TextStyle,
    width: f32,
) -> (El, f32) {
    let side = (s.theme.font_size + 15. * (width / Theme::DEFAULT_WIDTH).sqrt())
        .round()
        .clamp(22., 38.);
    let gap = (side * 0.3).round();
    let icon_size = (side * 0.58).round();
    let available = width - 40. - 28. - (side + gap);
    let with_toggle = available - (side + gap);
    let font = body_font.mono();
    let line_break = s.command.find(['\n', '\r']);
    let shown = match line_break {
        Some(end) if !s.command_open => format!("{}…", &s.command[..end]),
        _ => s.command.clone(),
    };
    let spans = highlighted(&shown, &s.warnings);
    let expandable =
        line_break.is_some() || rune::text::measure(&shown, &spans, font, None).0 > available;
    let expanded = expandable && s.command_open;
    let height = if expanded { 144. } else { 48. };
    let content = rune::rich_shared(shown, spans)
        .key("command-text")
        .hit()
        .selectable(true)
        .font(font)
        .self_start()
        .max_w(if expandable { with_toggle } else { available });
    let content = if expanded {
        content.wrap_anywhere()
    } else {
        content.truncate()
    };
    let region = col().key("command").grow(1.).h(height - 24.).child(content);
    let mut block = if expanded {
        row().py(10.)
    } else {
        row().items_center()
    }
    .w_full()
    .h(height)
    .px(14.)
    .gap(gap)
    .radius(12.)
    .fill(Color::srgb(0x202020))
    .color(Color::WHITE)
    .child(if expanded {
        region.hit().scroll(rune::ScrollSpec::default())
    } else {
        region.justify_center()
    });
    let button = |key, label| el().key(key).label(label).size(side, side).center();
    let copy_label = if s.japanese {
        "コマンド全文をコピー"
    } else {
        "Copy full command"
    };
    block = block.child(control(
        button(COPY.name, copy_label)
            .child(rune::icon(&COPY, icon_size).color(Color::WHITE))
            .on_press(|s: &mut OverlayState, tx: &mut rune::Tx| tx.copy(s.command.clone())),
        animate,
    ));
    if expandable {
        let label = match (s.japanese, expanded) {
            (true, false) => "展開",
            (true, true) => "縮小",
            (false, false) => "Expand",
            (false, true) => "Collapse",
        };
        let arrow = command_chevron(icon_size, expanded, accent(s).mix(Color::WHITE, 0.3));
        block = block.child(control(
            button("command-toggle", label)
                .fill(Color::srgb(0x363636))
                .child(arrow)
                .on_press(|s: &mut OverlayState| s.event(Event::ToggleCommand)),
            animate,
        ));
    }
    (block, height)
}

pub fn view(s: &OverlayState, cx: &mut Cx<OverlayState>) -> El {
    if finished(s) || (s.closed && cx.system_reduced_motion()) {
        return el();
    }
    let [r, g, b, a] = s.theme.background;
    let bg = Color { r, g, b, a };
    let animate = s.theme.animation && !cx.system_reduced_motion();
    let [r, g, b, a] = s.theme.foreground;
    let fg = monochrome(Color { r, g, b, a });
    let line_height = s.theme.font_size + 4.;
    let body_font = rune::TextStyle::new(s.theme.font_size, 400.).lh(line_height);
    let button = |label, action: fn(&mut OverlayState)| {
        let color = match label {
            "×" => Color::srgb(0xff5263),
            _ => fg,
        };
        let button = el()
            .key(label)
            .size(32., 32.)
            .center()
            .color(color)
            .child(text(label).color(color).font(rune::TextStyle::new(
                if label == "OK" {
                    s.theme.font_size
                } else {
                    17.
                },
                500.,
            )))
            .on_press(action);
        control(button, animate)
    };
    let compact =
        !s.expanded() || matches!(s.scene, Scene::Touch | Scene::Success | Scene::Running);
    let width = if compact {
        (s.theme.width * 380. / Theme::DEFAULT_WIDTH).max(320.)
    } else {
        s.theme.width
    };
    let heading = s.heading.as_deref().unwrap_or(s.label());
    let model_heading = s.sources.is_some() && s.heading.is_some();
    let leading = if let Some((harness, provider)) = &s.sources
        && s.scene != Scene::Success
    {
        brands::logos(harness, provider, body_font)
    } else {
        status_icon(s, accent(s), animate)
    };
    let delay = if animate { 0.06 } else { 0. };
    // Wait for the panel to expand before showing the command block.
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
                text(heading.to_owned())
                    .color(fg)
                    .font(rune::TextStyle::new(s.theme.font_size, 500.))
                    .key(if model_heading {
                        "agent-model".to_owned()
                    } else {
                        format!("heading-{:?}-{:?}", s.scene, s.touch)
                    })
                    .transition_motion(enter, rune::Curve::tween(0.09, rune::Easing::EASE_OUT))
                    .grow(1.)
                    .min_w(0.)
                    .truncate(),
            ),
        );
    if model_heading && s.scene != Scene::Agent {
        let status = match s.scene {
            Scene::Countdown => format!("{} {}s", s.label(), s.countdown),
            Scene::Running => format!("{} {:.1}s", s.label(), s.elapsed_seconds),
            _ => s.label().to_owned(),
        };
        header = header.child(
            text(status)
                .key(if s.scene == Scene::Error {
                    "agent-failure"
                } else {
                    "agent-status"
                })
                .color(accent(s))
                .font(body_font),
        );
    }
    if let Some((summary, _)) = &s.plan
        && matches!(s.scene, Scene::Agent | Scene::Countdown)
        && !s.collapsed
    {
        header = header.child(control(
            el().key("plan-toggle")
                .label(summary.clone())
                .h(30.)
                .px(6.)
                .center()
                .child(
                    text(format!(
                        "{} {}",
                        summary,
                        if s.plan_open { "▴" } else { "▾" }
                    ))
                    .font(body_font)
                    .color(if s.warnings.is_empty() {
                        fg
                    } else {
                        Color::srgb(0xff9266)
                    }),
                )
                .on_press(|s: &mut OverlayState| s.event(Event::TogglePlan)),
            animate,
        ));
    }
    if s.waiting.is_some() {
        header = header.child(waiting::indicators(s, body_font, fg));
    }
    let toggle = el()
        .key("collapse-toggle")
        .label(match (s.collapsed, s.japanese) {
            (false, true) => "折りたたむ",
            (true, true) => "展開する",
            (false, false) => "Collapse",
            (true, false) => "Expand",
        })
        .size(32., 32.)
        .center()
        .child(
            el().key("collapse-line")
                .size(12., 2.)
                .radius(1.)
                .fill(Color::WHITE),
        )
        .on_press(|s: &mut OverlayState| s.event(Event::ToggleCollapse));
    header = header
        .child(control(toggle, animate))
        .child(button("×", |s| s.event(Event::Close)));
    header = drag::collapsible(header, s);
    if s.collapsed {
        header = header.hit();
    }
    let code = (s.expanded() && !s.command.is_empty())
        .then(|| command_block(s, animate, body_font, width));
    let details_height = if s.plan_open && !s.command_open {
        132.
    } else if code.is_some() {
        3. * line_height
    } else {
        104.
    };
    let keyboard = (s.scene == Scene::Secret)
        .then(|| s.keyboard.label())
        .flatten();
    let height = if !s.expanded() {
        44.
    } else if let Some((_, height)) = &code {
        68. + height
            + if s.details.is_empty() {
                0.
            } else {
                details_height + 12.
            }
    } else if s.scene == Scene::Secret || s.scene == Scene::Confirm {
        116. + if keyboard.is_some() { 32. } else { 0. }
            + if s.details.is_empty() {
                0.
            } else {
                details_height + 12.
            }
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
        .on_selection_change(|s: &mut OverlayState, change, _| {
            s.event(Event::Selection(change.selection().is_some()))
        })
        .on_focus_within_change(|s: &mut OverlayState, within, _| s.focused = within)
        // Wayland delivers Escape to the focused surface even if no field has focus.
        .on_escape(|s: &mut OverlayState, _| s.event(Event::Close));
    if s.collapsed {
        body = body.on_hover_change(|s: &mut OverlayState, inside, tx| {
            s.event(Event::Hover(inside));
            tx.animated();
        });
    }
    if s.expanded() {
        let plan = s.plan.as_ref().filter(|_| s.plan_open);
        let details = plan.map_or(s.details.as_str(), |(_, text)| text.as_str());
        if !details.is_empty() {
            let details_width = width - 40.;
            let overflow = rune::text::measure(details, &[], body_font, Some(details_width)).1
                > details_height;
            let content = text(details.to_owned())
                .hit()
                .selectable(true)
                .font(body_font)
                .color(fg.alpha(fg.a * 0.8))
                .key(if plan.is_some() {
                    "plan-text"
                } else {
                    "details-text"
                })
                .self_start()
                .max_w(details_width)
                .wrap();
            let region = col()
                .key("details")
                .enter_delay(delay)
                .transition_motion(enter, rune::Anim::INSTANT)
                .w_full()
                .h(details_height)
                .child(content);
            body = body.child(if overflow {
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
        if !model_heading && s.scene == Scene::Running {
            body = body.child(
                text(format!("{:.1}s", s.elapsed_seconds))
                    .font(body_font)
                    .color(fg),
            );
        }
        if !model_heading && s.scene == Scene::Countdown {
            body = body.child(text(format!("{}", s.countdown)).font(body_font).color(fg));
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
                        rune::secret_input(&s.secret, body_font)
                            .key("secret")
                            .hit()
                            .w_full()
                            .h(32.)
                            .on_physical_input(|s: &mut OverlayState, input, tx| {
                                let before = s.keyboard.caps_lock;
                                s.keyboard.observe(input, tx.key_modifier_state());
                                before != s.keyboard.caps_lock
                            })
                            .on_secret_edit(|s: &mut OverlayState| &mut s.secret)
                            .on_submit(|s: &mut OverlayState, _| s.submit_credential()),
                    ),
            );
        }
        if let Some(label) = keyboard {
            body = body.child(
                text(label)
                    .key("keyboard")
                    .h(20.)
                    .font(rune::TextStyle::new(14., 500.))
                    .color(if s.keyboard.caps_lock == Some(true) {
                        Color::srgb(0xff9266)
                    } else {
                        fg
                    }),
            );
        }
        if s.scene == Scene::Confirm {
            body = body.child(
                row()
                    .gap(12.)
                    .child(button("OK", |s| s.submit_credential()))
                    .child(button("×", |s| s.event(Event::Close))),
            );
        }
    }
    if s.closed {
        body = body.inert();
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
            // The panel already animates its exit. Remove the entire row without a second fade.
            .transition(rune::Transition::none())
            .w_full()
            .child(rune::spacer())
            .child(card)
            .child(rune::spacer()),
    )
}
/// Configure keyboard input for the initial scene without reserving screen space.
/// Showing requires a display lease from the caller.
pub fn overlay_spec(scene: Scene, theme: &Theme) -> rune::OverlaySpec<OverlayState> {
    rune::OverlaySpec::new("Keyveil", overlay_size(theme), view)
        .edge(rune::ScreenEdge::Top)
        .margin(0.)
        .wayland_layer(rune::WaylandLayer::Overlay)
        .exclusive_zone(rune::ExclusiveZone::Ignore)
        .options(rune::OverlayOptions {
            input: rune::OverlayInput::Regions,
            // Prepare the surface before show so Rune can apply release_keys before mapping.
            prewarm: true,
            keys: match scene {
                Scene::Touch | Scene::Agent | Scene::Countdown | Scene::Secret | Scene::Confirm => {
                    rune::KeyPolicy::OnDemand
                }
                _ => rune::KeyPolicy::None,
            },
            follow_pointer: false,
            ..Default::default()
        })
}
pub fn focus(overlay: &rune::OverlayHandle<OverlayState>) {
    let handle = overlay.clone();
    overlay.update(move |state, tx| {
        if state.closed || state.hidden {
            return;
        }
        state.event(Event::Focus);
        handle.request_keys();
        tx.focus(
            if state.scene == Scene::Secret {
                "secret"
            } else {
                "collapse-toggle"
            },
            true,
        );
    });
}
fn show_unfocused(overlay: &rune::OverlayHandle<OverlayState>) {
    overlay.show();
    // Niri may focus an OnDemand layer at map time. Enable it only after mapping.
    overlay.release_keys();
    // A remap creates a fresh OnDemand surface. Rune skips key requests in
    // its creation turn, so release again on the next update before first paint.
    let keys = overlay.clone();
    overlay.update_if(move |state, _| {
        if !state.closed && !state.hidden {
            keys.release_keys();
        }
        false
    });
    let handle = overlay.clone();
    overlay.after_presented(move |state, outcome, tx| {
        if outcome.is_presented() && !state.closed && !state.hidden {
            state.mapped = true;
            handle.request_keys();
        } else if !state.mapped && !state.hidden {
            state.event(Event::Close);
        }
        tx.wake_after(std::time::Duration::ZERO);
    });
}

mod outputs;
mod placement;

fn output_target(output: Option<&str>, displays: &[rune::Display]) -> rune::DisplayTarget {
    output
        .and_then(|name| displays.iter().find(|d| d.name.as_deref() == Some(name)))
        .and_then(|d| d.id.clone())
        .map(rune::DisplayTarget::Id)
        .unwrap_or_default()
}

/// The caller owns the lease and must close the handle on revocation.
pub fn launch(
    mut state: OverlayState,
    policy: keyveil_core::Overlay,
    on_ready: impl FnOnce(rune::OverlayHandle<OverlayState>, rune::AppHandle<OverlayState>) + 'static,
) -> Result<(), String> {
    // The CLI must persist the result and return the observed exit status after quit.
    rune::orderly_exit();
    let placement = placement::Placement::prepare(policy, &mut state);
    let output = placement.policy.output.clone();
    let hidden = state.hidden;
    let secret = state.scene == Scene::Secret;
    let (_stop, stopped) = std::sync::mpsc::channel();
    let mut spec = rune::AppSpec::new(
        "Keyveil",
        overlay_size(&state.theme),
        || OverlayState::new(Scene::Touch),
        view,
    );
    spec.poll = Some(poll_overlay);
    spec.fonts = fonts()?;
    spec.families = FONT_FAMILIES;
    rune::try_run_windows_with_args(Default::default(), [], move |displays| {
        let mut app = rune::App::new(spec).windowless();
        let mut panel = overlay_spec(state.scene, &state.theme);
        panel.options.display = output_target(output.as_deref(), displays);
        let target = panel.options.display.clone();
        let overlay = app.overlay(panel, state);
        app = app.on_displays(outputs::watch(
            overlay.clone(),
            target,
            placement.monitored(),
            move |displays| output_target(output.as_deref(), displays),
        ));
        placement.monitor(overlay.clone(), stopped, secret);
        on_ready(overlay.clone(), app.handle());
        if !hidden {
            show_unfocused(&overlay);
        }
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
pub const FONT_FAMILIES: (&str, &str) = ("IBM Plex Sans JP", "OpenMono");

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
pub fn command_visible(s: &OverlayState) -> bool {
    !s.closed && !s.held() && !s.command.is_empty() && (!s.theme.animation || s.last_tick >= ENTER)
}

pub fn finished(s: &OverlayState) -> bool {
    s.closed
        && (!s.theme.animation
            || (s.scene == Scene::Success && s.elapsed_seconds >= SUCCESS_DURATION)
            || s.exit_started
                .is_some_and(|start| s.last_tick - start >= EXIT))
}

fn poll_overlay(s: &mut OverlayState, now: f64, tx: &mut rune::Tx) -> bool {
    if !s.mapped && !s.closed {
        return false;
    }
    poll_live(s, now, tx)
}

/// Native windows can spend most of the entry time preparing their first frame.
/// Scripted snapshots use `poll` directly with an explicit timeline.
pub fn live_time(s: &mut OverlayState, now: f64) -> f64 {
    let origin = *s.first_poll.get_or_insert(now);
    (now - origin).max(0.)
}

pub fn poll_live(s: &mut OverlayState, now: f64, tx: &mut rune::Tx) -> bool {
    let now = live_time(s, now);
    poll(s, now, tx)
}

pub fn poll(s: &mut OverlayState, now: f64, tx: &mut rune::Tx) -> bool {
    if finished(s) {
        return false;
    }
    if s.closed {
        // Closing during automatic dismissal must not restart the exit.
        let start = if s.scene == Scene::Success && s.elapsed_seconds >= SUCCESS_EXIT {
            s.last_tick - (s.elapsed_seconds - SUCCESS_EXIT)
        } else {
            now
        };
        s.exit_started.get_or_insert(start);
        s.last_tick = now;
        if !finished(s) {
            tx.wake_after(std::time::Duration::ZERO);
        }
        return true;
    }
    let changed = s.scene != s.last_scene;
    let entering = s.theme.animation && s.last_tick < ENTER;
    let icon_was_animating = icon_animating(s);
    let touching = s.scene == Scene::Touch && s.touch == Touch::Confirmed && s.touch_progress < 1.;
    if s.theme.animation && (changed || touching) {
        tx.animated();
    }
    // The compositor can run the waiting pulse without polling the view.
    if touching && s.touch_progress == 0. && now - s.last_tick > 0.32 {
        s.last_tick = now;
    }
    s.tick(now);
    let exiting =
        s.theme.animation && s.scene == Scene::Success && s.elapsed_seconds >= SUCCESS_EXIT;
    let clock = s.scene == Scene::Running || (s.scene == Scene::Countdown && s.sources.is_none());
    if !s.closed {
        if entering || touching || exiting || icon_animating(s) {
            tx.wake_after(std::time::Duration::ZERO);
        } else if clock {
            tx.wake_after(std::time::Duration::from_millis(100));
        } else if s.scene == Scene::Success {
            let wake = if s.theme.animation {
                SUCCESS_EXIT
            } else {
                SUCCESS_DURATION
            };
            tx.wake_after(std::time::Duration::from_secs_f64(wake - s.elapsed_seconds));
        }
    }
    changed || entering || touching || exiting || icon_was_animating || clock || s.closed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_requires_complete_reveal_and_expanded_content() {
        let mut s = OverlayState::new(Scene::Agent);
        s.theme.animation = true;
        s.command = "sudo test".into();
        s.tick(ENTER - 0.001);
        assert!(!command_visible(&s));
        s.tick(ENTER);
        assert!(command_visible(&s));
        s.event(Event::ToggleCollapse);
        assert!(!command_visible(&s));
    }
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
    fn warning_color_stays_on_the_flag() {
        let command = r#"sudo "-k" "--" "/bin/rm" "-rf" "日本語""#;
        let start = command.find("\"-rf\"").unwrap();
        let range = start..start + 5;
        let spans = highlighted(command, std::slice::from_ref(&range));
        let marked: String = spans
            .iter()
            .filter(|s| s.weight == Some(650.))
            .map(|s| &command[s.start as usize..s.end as usize])
            .collect();
        assert_eq!(marked, r#""-rf""#);
    }
    #[test]
    fn shell_colors_are_valid_for_full_and_abbreviated_utf8_commands() {
        for command in [
            r#"sudo -k -- printf "日本語" """#,
            "sudo -k -- printf \"日本…",
        ] {
            let spans = command_spans(command);
            assert!(
                spans
                    .iter()
                    .any(|span| span.color.is_some_and(|c| c.r != c.g || c.g != c.b)
                        && command[span.start as usize..span.end as usize].contains('日'))
            );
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

#[cfg(test)]
mod motion_tests {
    use super::*;
    #[test]
    fn late_first_poll_still_reveals_the_whole_panel() {
        for scene in [Scene::Touch, Scene::Agent, Scene::Secret, Scene::Confirm] {
            let mut s = OverlayState::new(scene);
            s.command = "test".into();
            poll_overlay(&mut s, 0., &mut rune::Tx::default());
            s.mapped = true;
            poll_overlay(&mut s, 2., &mut rune::Tx::default());
            assert_eq!(reveal(&s), 0.);
            assert!(!command_visible(&s));
            poll_overlay(&mut s, 2.1, &mut rune::Tx::default());
            assert!((0.1..0.9).contains(&reveal(&s)));
            poll_overlay(&mut s, 2.35, &mut rune::Tx::default());
            assert_eq!(reveal(&s), 1.);
            assert!(command_visible(&s));
        }
    }

    #[test]
    fn closing_before_presentation_does_not_wait_for_mapping() {
        let mut s = OverlayState::new(Scene::Touch);
        s.event(Event::Close);
        poll_overlay(&mut s, 2., &mut rune::Tx::default());
        poll_overlay(&mut s, 2.3, &mut rune::Tx::default());
        assert!(finished(&s));
    }

    #[test]
    fn success_repaints_through_the_last_icon_frame_then_sleeps() {
        for scene in [Scene::Running, Scene::Secret] {
            let mut s = OverlayState::new(scene);
            poll(&mut s, 0., &mut rune::Tx::default());
            poll(&mut s, 1., &mut rune::Tx::default());
            s.scene = Scene::Success;
            for dt in [0., 0.15, 0.4, 0.55] {
                let mut tx = rune::Tx::default();
                assert!(poll(&mut s, 1. + dt, &mut tx));
                assert!(tx.wakes.iter().any(std::time::Duration::is_zero));
            }
            let mut tx = rune::Tx::default();
            assert!(poll(&mut s, 1.9, &mut tx));
            assert!(!tx.wakes.iter().any(std::time::Duration::is_zero));
        }
    }

    #[test]
    fn branded_success_shows_check_and_model() {
        let mut s = OverlayState::new(Scene::Success);
        s.sources = Some(("Codex".into(), "OpenAI".into()));
        s.heading = Some("Model".into());
        s.collapsed = true;
        let mut rt = rune::Runtime::new(s, view, OVERLAY_SIZE, rune::Env::new(true, 1.));
        rt.poll = Some(poll);
        for _ in 0..60 {
            rt.frame(1. / 60.);
        }
        assert!(rt.find("SUCCESS").is_some());
        assert!(rt.find("agent-model").is_some());
    }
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
