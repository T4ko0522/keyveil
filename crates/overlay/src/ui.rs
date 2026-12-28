use crate::*;
mod brands;
mod confirm;
mod devices;
mod drag;
pub(crate) mod keyboard;
mod review;
pub(crate) mod shaders;
mod style;
mod waiting;
mod wayland;
pub use rune::PresentedOutcome;
use rune::{Color, Cx, El, col, el, row, text};
use style::*;
const EXPANDED_LIP: f32 = 20.;
pub const OVERLAY_SIZE: (f32, f32) = (Theme::DEFAULT_WIDTH + 2. * EXPANDED_LIP, 328.);
pub fn overlay_size(theme: &Theme) -> (f32, f32) {
    (
        ((theme.width + 2. * EXPANDED_LIP) * theme.scale).ceil(),
        (OVERLAY_SIZE.1 * theme.scale).ceil(),
    )
}

static EYE: rune::Icon = rune::Icon {
    name: "reveal",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.8"><path d="M2 12Q12 -3 22 12Q12 27 2 12Z"/><circle cx="12" cy="12" r="3"/></g>"#,
};
static EYE_OFF: rune::Icon = rune::Icon {
    name: "hide",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 3l18 18M9 5a11 11 0 0 1 3-.5Q18 4.5 22 12a21 21 0 0 1-3 4M6 6Q3.5 8 2 12q6 11 16 6M10 10a3 3 0 0 0 4 4"/></g>"#,
};
static KEYBOARD: rune::Icon = rune::Icon {
    name: "keyboard-layout",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><rect x="1.5" y="5" width="21" height="14" rx="2"/><path d="M5 9h.2M9 9h.2M13 9h.2M17 9h.2M6 12h.2M10 12h.2M14 12h.2M18 12h.2M8 15h8"/></g>"#,
};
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

fn folded_provider_command(s: &OverlayState) -> Option<&str> {
    s.provider_command.as_deref().filter(|_| !s.command_open)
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
    let original = folded_provider_command(s);
    let line_break = s.command.find(['\n', '\r']);
    let shown = match (original, line_break) {
        (Some(command), _) => command.to_owned(),
        (_, Some(end)) if !s.command_open => format!("{}…", &s.command[..end]),
        _ => s.command.clone(),
    };
    let spans = if original.is_some() {
        command_spans(&shown)
    } else {
        highlighted(&shown, &s.warnings)
    };
    let expandable = s.provider_command.is_some()
        || line_break.is_some()
        || rune::text::measure(&shown, &spans, font, None).0 > available;
    let expanded = expandable && s.command_open;
    let line_height = font.line_px().ceil();
    let text_height = if expanded {
        rune::text::measure_with(
            &shown,
            &spans,
            font,
            Some(with_toggle),
            rune::text::RichLayoutOptions::new().wrap_anywhere(),
        )
        .1
        .ceil()
    } else {
        line_height
    };
    let multiline = text_height > line_height;
    let height = if multiline {
        let limit = if s.sudo_review.is_some() { 96. } else { 144. };
        (text_height + 24.).clamp((side + 20.).max(48.), limit)
    } else {
        side + 8.
    };
    let content = rune::rich_shared(shown, spans)
        .key("command-text")
        .hit()
        .selectable(true)
        .font(font)
        .self_start()
        .max_w(if expandable { with_toggle } else { available });
    let content = if original.is_some() {
        content.truncate_middle()
    } else if expanded {
        content.wrap_anywhere()
    } else {
        content.truncate()
    };
    let region = col().key("command").grow(1.).child(content);
    let mut block = if multiline {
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
    .child(if multiline {
        region
            .h(height - 24.)
            .hit()
            .scroll(rune::ScrollSpec::default())
    } else {
        region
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
            .on_press(|s: &mut OverlayState, tx: &mut rune::Tx| {
                tx.copy(folded_provider_command(s).unwrap_or(&s.command).to_owned())
            }),
        animate,
    ));
    if expandable {
        let label = match (s.japanese, expanded) {
            (true, false) if original.is_some() => "昇格時のコマンドを表示",
            (false, false) if original.is_some() => "Show elevation command",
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
    cx.zoom(s.theme.scale);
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
    let close_color = Color::srgb(0xff5263);
    let close = el()
        .key("×")
        .size(32., 32.)
        .center()
        .label(if s.japanese { "閉じる" } else { "Close" })
        .child(
            text("×")
                .color(close_color)
                .font(rune::TextStyle::new(17., 500.)),
        )
        .on_press(|s: &mut OverlayState| s.cancel_credential());
    let compact = !s.expanded()
        || matches!(
            s.scene,
            Scene::Touch | Scene::Acknowledged | Scene::Success | Scene::Running
        );
    let width = if compact {
        (s.theme.width * 380. / Theme::DEFAULT_WIDTH).max(320.)
    } else if s.scene == Scene::Confirm {
        s.theme.width.min(460.)
    } else {
        s.theme.width
    };
    let heading = s.heading.as_deref().unwrap_or(s.label());
    let device_heading;
    let heading = if let Some(message) = devices::message(s) {
        device_heading = format!("{message} · {heading}");
        device_heading.as_str()
    } else {
        heading
    };
    let model_heading = s.sources.is_some() && s.heading.is_some();
    let leading = if let Some((harness, provider)) = &s.sources
        && !matches!(s.scene, Scene::Success | Scene::Error | Scene::Unknown)
    {
        brands::logos(
            harness,
            provider,
            s.model_id.as_deref().unwrap_or_default(),
            body_font,
        )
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
    if s.operation.is_some() && s.scene == Scene::Running {
        header = header.child(
            text(format!("{:.1}s", s.elapsed_seconds))
                .key("signing-time")
                .font(body_font)
                .color(accent(s)),
        );
    }
    if model_heading && s.scene != Scene::Agent && s.sudo_review.is_none() {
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
    if let Some(plan) = &s.plan
        && (matches!(s.scene, Scene::Agent | Scene::Countdown) || s.sudo_review.is_some())
        && !s.collapsed
    {
        header = header.child(control(
            el().key("plan-toggle")
                .label(plan.summary.clone())
                .h(30.)
                .px(6.)
                .center()
                .child(
                    text(format!(
                        "{} {}",
                        plan.summary,
                        if s.plan_open { "▴" } else { "▾" }
                    ))
                    .font(body_font)
                    .color(if !s.warnings.is_empty() {
                        Color::srgb(0xff9266)
                    } else if s.provider_command.is_some() {
                        fg
                    } else {
                        review::plan_color(PlanTone::Source)
                    }),
                )
                .on_press(|s: &mut OverlayState| s.event(Event::TogglePlan)),
            animate,
        ));
    }
    if s.waiting.is_some() {
        header = header.child(waiting::indicators(s, body_font, fg));
    }
    let secret = s.scene == Scene::Secret;
    let has_caption = secret && !s.secret_label.is_empty();
    let details_width = width - 40.;
    let keyboard = secret.then(|| s.keyboard.label()).flatten();
    let metadata = || {
        let layout_width = if has_caption {
            details_width * 0.55
        } else {
            // Reserve space for the title, action buttons and input method.
            (details_width - 310.).max(32.)
        };
        let mut metadata = row().key("keyboard-metadata").items_center().gap(6.);
        if let Some(label) = keyboard.clone() {
            let color = if s.keyboard.caps_lock == Some(true) {
                Color::srgb(0xff9266)
            } else {
                fg.alpha(fg.a * 0.75)
            };
            metadata = metadata
                .child(rune::icon(&KEYBOARD, 16.).color(color))
                .child(
                    text(label)
                        .key("keyboard")
                        .font(body_font)
                        .color(color)
                        .max_w(layout_width)
                        .truncate(),
                );
        }
        if let Some(method) = s.keyboard.method {
            let (symbol, name) = method.badge(s.japanese);
            metadata = metadata
                .child(
                    el().key("input-method-icon")
                        .size(16., 16.)
                        .radius(4.)
                        .fill(fg.alpha(fg.a * 0.16))
                        .center()
                        .child(text(symbol).font(rune::TextStyle::new(11., 600.))),
                )
                .child(
                    text(name)
                        .key("input-method")
                        .font(body_font)
                        .color(fg.alpha(fg.a * 0.85)),
                );
        }

        metadata
    };
    if secret && s.expanded() && !has_caption && (keyboard.is_some() || s.keyboard.method.is_some())
    {
        header = header.child(metadata());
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
        .child(control(close, animate));
    header = drag::collapsible(header, s);
    if s.collapsed {
        header = header.hit();
    }
    let code = (s.expanded() && !s.command.is_empty())
        .then(|| command_block(s, animate, body_font, width));
    const CODE_GAP: f32 = 8.;
    const FIELD_HEIGHT: f32 = 44.;
    const FIELD_BOTTOM_INSET: f32 = 16.;
    let auth_hint = code.as_ref().and_then(|_| review::auth_hint(s));
    let confirmation = (s.expanded() && s.scene == Scene::Confirm)
        .then(|| confirm::actions(s, details_width, body_font, animate));
    let details = confirmation
        .as_ref()
        .map(|c| c.details.as_str())
        .unwrap_or(&s.details);
    let inline_width = confirmation.as_ref().and_then(|c| c.inline_width);
    let details_width = inline_width.unwrap_or(details_width);
    let (content, measured_height) = if !s.expanded() || details.is_empty() {
        (None, 0.)
    } else if code.is_some() {
        let (content, height) = review::content(s, body_font, fg, details_width);
        (Some(content), height)
    } else {
        let content = text(details.to_owned())
            .hit()
            .selectable(true)
            .font(body_font)
            .color(fg.alpha(fg.a * 0.8))
            .key("details-text")
            .self_start()
            .max_w(details_width)
            .wrap();
        (
            Some(content),
            rune::text::measure(details, &[], body_font, Some(details_width)).1,
        )
    };
    let mut details_height = if secret || confirmation.is_some() {
        measured_height
            .ceil()
            .min(if s.repeat_label.is_some() { 52. } else { 104. })
    } else if s.plan_open {
        measured_height
            .ceil()
            .min(if s.command_open { 104. } else { 132. })
    } else if code.is_some() {
        let gap = if s.directory.is_some() {
            review::LOCATION_GAP
        } else {
            0.
        };
        measured_height.ceil().min(3. * line_height + gap)
    } else {
        104.
    };
    let caption_height = if has_caption {
        line_height.max(16.) + 8.
    } else {
        0.
    };
    let pin_notice = secret.then_some(s.pin_notice.as_deref()).flatten();
    let notice_height = pin_notice.map_or(0., |notice| {
        rune::text::measure(notice, &[], body_font, Some(details_width))
            .1
            .ceil()
    });
    let height = if !s.expanded() {
        44.
    } else if let Some((_, command_height)) = &code {
        // Reserve the command, mode and field before sizing the scrollable plan.
        let fixed = 4.
            + 32.
            + CODE_GAP
            + command_height
            + if secret {
                CODE_GAP + caption_height + FIELD_HEIGHT + FIELD_BOTTOM_INSET
            } else {
                20. + auth_hint.map_or(0., |_| CODE_GAP + line_height.max(16.))
            };
        if details.is_empty() {
            fixed
        } else {
            details_height = details_height.min(OVERLAY_SIZE.1 - fixed - CODE_GAP);
            fixed + CODE_GAP + details_height
        }
    } else if secret {
        // Top inset, header, gap, input, bottom inset.
        4. + 32.
            + 8.
            + FIELD_HEIGHT
            + if s.repeat_label.is_some() {
                FIELD_HEIGHT + 8.
            } else {
                0.
            }
            + FIELD_BOTTOM_INSET
            + caption_height
            + if pin_notice.is_some() {
                notice_height + 8.
            } else {
                0.
            }
            + if details.is_empty() {
                0.
            } else {
                details_height + 8.
            }
    } else if inline_width.is_some() {
        4. + 32. + 6. + confirm::HEIGHT + 12.
    } else if confirmation.is_some() {
        4. + 32.
            + 12.
            + confirm::HEIGHT
            + 16.
            + if details.is_empty() {
                0.
            } else {
                details_height + 12.
            }
    } else if s.details.is_empty() {
        if s.operation.is_none() && matches!(s.scene, Scene::Running | Scene::Countdown) {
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
        .gap(if code.is_some() {
            CODE_GAP
        } else if inline_width.is_some() {
            6.
        } else if secret {
            8.
        } else {
            12.
        })
        .corners([0., 0., s.theme.radius, s.theme.radius])
        .shadow(
            3.,
            4.,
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
        .on_escape(|s: &mut OverlayState, _| s.cancel_credential());
    if s.collapsed {
        body = body.on_hover_change(|s: &mut OverlayState, inside, tx| {
            s.event(Event::Hover(inside));
            tx.animated();
        });
    }
    if s.expanded() {
        let mut region = None;
        if let Some(content) = content {
            let overflow = measured_height > details_height;
            let description = col()
                .key("details")
                .enter_delay(delay)
                .transition_motion(enter, rune::Anim::INSTANT)
                .w(details_width)
                .h(details_height)
                .child(content);
            region = Some(if overflow {
                description.hit().scroll(rune::ScrollSpec::default())
            } else {
                description.clip_soft(0.)
            });
        }
        match (region, confirmation) {
            (Some(text), Some(c)) if inline_width.is_some() => {
                body = body.child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(12.)
                        .child(text)
                        .child(c.actions),
                );
            }
            (text, actions) => {
                if let Some(text) = text {
                    body = body.child(text);
                }
                if let Some(c) = actions {
                    body = body.child(row().w_full().child(rune::spacer()).child(c.actions));
                }
            }
        }
        if let Some((block, _)) = code {
            body = body.child(
                block
                    .key("command-block")
                    .enter_delay(edge_delay)
                    .transition_motion(enter, rune::Anim::INSTANT),
            );
        }
        if !secret && let Some(hint) = auth_hint {
            let color = fg.alpha(fg.a * 0.8);
            body = body.child(
                row()
                    .items_center()
                    .h(line_height.max(16.))
                    .gap(6.)
                    .child(sudo_auth_icon().color(color))
                    .child(
                        text(hint)
                            .key("sudo-auth-mode")
                            .font(body_font)
                            .color(color),
                    ),
            );
        }
        if s.operation.is_none() && !model_heading && s.scene == Scene::Running {
            body = body.child(
                text(format!("{:.1}s", s.elapsed_seconds))
                    .font(body_font)
                    .color(fg),
            );
        }
        if !model_heading && s.scene == Scene::Countdown {
            body = body.child(text(format!("{}", s.countdown)).font(body_font).color(fg));
        }
        if secret {
            if let Some(notice) = pin_notice {
                body = body.child(
                    text(notice.to_owned())
                        .key("pin-notice")
                        .font(body_font)
                        .color(Color::srgb(0xff9266))
                        .w_full()
                        .h(notice_height)
                        .wrap(),
                );
            }
            if has_caption {
                use keyveil_core::SudoAuthMode::{Both, Password};
                let (label, key) = match auth_hint {
                    Some(hint) => (hint, "sudo-auth-mode"),
                    None => (s.secret_label.as_str(), "secret-label"),
                };
                let mut caption = row()
                    .w_full()
                    .items_center()
                    .h(line_height.max(16.))
                    .gap(6.);
                if auth_hint.is_some() && matches!(s.sudo_auth_mode, Some(Password | Both)) {
                    caption = caption.child(sudo_auth_icon().color(fg));
                }
                let caption = caption
                    .child(
                        text(label.to_owned())
                            .key(key)
                            .font(body_font)
                            .grow(1.)
                            .min_w(0.)
                            .truncate(),
                    )
                    .child(metadata());
                body = body.child(caption);
            }
            let (key, icon, ja, en) = if s.secret.is_revealed() {
                ("hide-secret", &EYE_OFF, "入力を隠す", "Hide input")
            } else {
                ("reveal-secret", &EYE, "入力を表示", "Show input")
            };
            let remap_on_press = s.hyprland_secret && !cx.window_focused();
            // Consuming a physical key prevents Rune's text and submit handlers
            // from seeing it. Both fields only observe modifier changes.
            let observe_keyboard =
                |s: &mut OverlayState, input: &rune::PhysicalInput, tx: &mut rune::Tx| {
                    if matches!(input, rune::PhysicalInput::FocusLost) {
                        s.secret.set_revealed(false);
                        s.keyboard.caps_lock = None;
                        return true;
                    }
                    let before = s.keyboard.caps_lock;
                    s.keyboard.observe(input, tx.key_modifier_state());
                    before != s.keyboard.caps_lock
                };
            let field = row()
                .key("secret-field")
                .instant_changes()
                .items_center()
                .w_full()
                .h(FIELD_HEIGHT)
                .px(8.)
                .radius(10.)
                .fill(Color::srgb(if s.focused { 0x363636 } else { 0x202020 }))
                .child(
                    rune::secret_input(&s.secret, body_font)
                        .layer_opacity(if s.password_feedback == crate::PasswordFeedback::Silent {
                            0.
                        } else {
                            1.
                        })
                        .align(rune::Align::Start)
                        .key("secret")
                        .hit()
                        .grow(1.)
                        .min_w(0.)
                        .h(FIELD_HEIGHT)
                        .py((FIELD_HEIGHT - line_height) / 2.)
                        .on_physical_input(observe_keyboard)
                        .on_input_press(move |s: &mut OverlayState, _, _| {
                            s.remap_on_press = remap_on_press;
                            false
                        })
                        .on_secret_edit(|s: &mut OverlayState| &mut s.secret)
                        .on_submit(|s: &mut OverlayState, tx| {
                            if s.repeat_label.is_some() {
                                tx.focus("repeat-secret", true);
                            } else {
                                s.submit_credential();
                            }
                        }),
                );
            body = body.child(if s.password_feedback == crate::PasswordFeedback::Silent {
                field
            } else {
                field.child(control(
                    el().key(key)
                        .label(if s.japanese { ja } else { en })
                        .size(32., 32.)
                        .center()
                        .preserve_focus_on_press(true)
                        .on_press(|s: &mut OverlayState| {
                            s.secret.toggle_visibility();
                        })
                        .child(rune::icon(icon, 19.).color(fg.alpha(fg.a * 0.85))),
                    false,
                ))
            });
            if let Some(label) = &s.repeat_label {
                let label = if !label.is_empty() {
                    label.as_str()
                } else if s.japanese {
                    "再入力"
                } else {
                    "Repeat"
                };
                body = body.child(
                    row()
                        .key("repeat-field")
                        .instant_changes()
                        .items_center()
                        .w_full()
                        .h(FIELD_HEIGHT)
                        .px(8.)
                        .gap(8.)
                        .radius(10.)
                        .fill(Color::srgb(0x202020))
                        .child(
                            text(label.to_owned())
                                .font(body_font)
                                .max_w(details_width * 0.45)
                                .truncate(),
                        )
                        .child(
                            rune::secret_input(&s.repeat_secret, body_font)
                                .align(rune::Align::Start)
                                .key("repeat-secret")
                                .hit()
                                .grow(1.)
                                .min_w(0.)
                                .h(FIELD_HEIGHT)
                                .py((FIELD_HEIGHT - line_height) / 2.)
                                .on_physical_input(observe_keyboard)
                                .on_secret_edit(|s: &mut OverlayState| &mut s.repeat_secret)
                                .on_submit(|s: &mut OverlayState, tx| {
                                    s.submit_credential();
                                    if s.scene == Scene::Secret && !s.closed && !s.held() {
                                        tx.focus("secret", true);
                                    }
                                }),
                        ),
                );
            }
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
mod panel;
pub use panel::{Panel, focus, overlay_spec};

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
    on_ready: impl FnOnce(Panel, rune::AppHandle<OverlayState>) + 'static,
) -> Result<(), String> {
    // The CLI must persist the result and return the observed exit status after quit.
    rune::orderly_exit();
    shaders::register();
    let placement = placement::Placement::prepare(policy, &mut state);
    let output = placement.policy.output.clone();
    let hidden = state.hidden;
    let secret = matches!(state.scene, Scene::Secret | Scene::Agent | Scene::Countdown)
        || (state.await_delivery && matches!(state.scene, Scene::Information | Scene::Error));
    state.hyprland_secret = secret
        && keyveil_core::monitors::configured_compositor().is_ok_and(|name| name == "hyprland");
    let (_stop, stopped) = std::sync::mpsc::channel();
    let (_devices, stop_devices) = std::sync::mpsc::channel();
    let mut spec = rune::AppSpec::new(
        "Keyveil",
        overlay_size(&state.theme),
        || OverlayState::new(Scene::Touch),
        view,
    );
    spec.poll = Some(poll_overlay);
    spec.fonts = fonts()?;
    spec.families = FONT_FAMILIES;
    // Keyveil opens only an overlay. Skip Rune's main-window GPU prewarm.
    let options = rune::RunOptions { accessory: true };
    // Rune accepts an empty window list as a successful run.
    let registered = std::rc::Rc::new(std::cell::Cell::new(false));
    let panel_registered = registered.clone();
    rune::try_run_windows_with_args(options, [], move |displays| {
        let mut app = rune::App::new(spec).windowless();
        let target = output_target(output.as_deref(), displays);
        let overlay = Panel::new(&mut app, state, target.clone())?;
        panel_registered.set(true);
        app = app.on_displays(outputs::watch(
            overlay.clone(),
            target,
            placement.monitored(),
            move |displays| output_target(output.as_deref(), displays),
        ));
        placement.monitor(overlay.clone(), stopped, secret);
        devices::monitor(overlay.clone(), stop_devices);
        on_ready(overlay.clone(), app.handle());
        if !hidden {
            overlay.show();
        }
        Some(rune::WindowSpec::from_app("keyveil", app))
    })?;
    if !registered.get() {
        return Err("Wayland panel was not registered".into());
    }
    Ok(())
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
            use std::io::Read;
            let mut bytes = Vec::new();
            keyveil_core::host::open_regular(path)
                .and_then(|mut file| file.read_to_end(&mut bytes))
                .map_err(|_| format!("cannot read {key}"))?;
            if bytes.is_empty() {
                return Err(format!("empty {key}"));
            }
            fonts.push(bytes.leak() as &'static [u8]);
        }
    }
    Ok(fonts.leak())
}
#[test]
fn notices_must_be_visible_before_acknowledgement() {
    let mut state = OverlayState::new(Scene::Information);
    state.theme.animation = false;
    assert!(!notice_visible(&state));
    state.mapped = true;
    assert!(notice_visible(&state));
    state.hidden = true;
    assert!(!notice_visible(&state));
}

pub fn notice_visible(s: &OverlayState) -> bool {
    matches!(s.scene, Scene::Information | Scene::Error)
        && s.mapped
        && !s.closed
        && !s.held()
        && (!s.theme.animation || s.last_tick >= ENTER)
}

pub fn input_ready(s: &OverlayState) -> bool {
    matches!(s.scene, Scene::Secret | Scene::Confirm)
        && s.mapped
        && s.keys_enabled
        && !s.closed
        && !s.held()
        && (!s.theme.animation || s.last_tick >= ENTER)
}

pub fn command_visible(s: &OverlayState) -> bool {
    !s.closed && !s.held() && !s.command.is_empty() && (!s.theme.animation || s.last_tick >= ENTER)
}

pub fn finished(s: &OverlayState) -> bool {
    s.closed
        && (!s.theme.animation
            || s.auto_close_due()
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
        let start = auto_exit(s)
            .filter(|&exit| s.elapsed_seconds >= exit)
            .map_or(now, |exit| s.last_tick - (s.elapsed_seconds - exit));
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
    let touching = s.scene == Scene::Touch && s.touch.shows_check() && s.touch_progress < 1.;
    if s.theme.animation && (changed || touching) {
        tx.animated();
    }
    // The compositor can run the waiting pulse without polling the view.
    if touching && s.touch_progress == 0. && now - s.last_tick > 0.32 {
        s.last_tick = now;
    }
    s.tick(now);
    let exit = auto_exit(s);
    let exiting = exit.is_some_and(|start| s.elapsed_seconds >= start);
    let clock = s.scene == Scene::Running || (s.scene == Scene::Countdown && s.sources.is_none());
    if !s.closed {
        if entering || touching || exiting || icon_animating(s) {
            tx.wake_after(std::time::Duration::ZERO);
        } else if clock {
            tx.wake_after(std::time::Duration::from_millis(100));
        } else if let Some(wake) = exit {
            tx.wake_after(std::time::Duration::from_secs_f64(wake - s.elapsed_seconds));
        }
    }
    changed || entering || touching || exiting || icon_was_animating || clock || s.closed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_input_requires_a_revealed_interactive_panel() {
        for scene in [Scene::Secret, Scene::Confirm, Scene::Information] {
            let mut state = OverlayState::new(scene);
            state.theme.animation = true;
            state.keys_enabled = true;
            state.mapped = true;
            state.tick(ENTER - 0.001);
            assert!(!input_ready(&state));
            state.mapped = false;
            state.tick(ENTER);
            assert!(!input_ready(&state));
            state.mapped = true;
            assert_eq!(input_ready(&state), scene != Scene::Information);
            state.keys_enabled = false;
            assert!(!input_ready(&state));
            state.keys_enabled = true;
            state.hidden = true;
            assert!(!input_ready(&state));
        }
    }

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
    fn only_an_unfocused_hyprland_field_requests_remapping_on_press() {
        for (hyprland, focused, expected) in [
            (true, false, true),
            (true, true, false),
            (false, false, false),
        ] {
            let mut state = OverlayState::new(Scene::Secret);
            state.hyprland_secret = hyprland;
            state.theme.animation = hyprland;
            let mut rt = rune::Runtime::new(state, view, OVERLAY_SIZE, rune::Env::new(true, 1.));
            rt.frame(0.);
            rt.window_focus(focused);
            rt.frame(0.4);
            assert_eq!(rt.window_focused(), focused);
            let (x, y) = rt.find("secret").unwrap();
            assert!(y > 0.);
            rt.pointer_move(x, y);
            assert!(!rt.state.remap_on_press);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.5);
            assert_eq!(rt.state.remap_on_press, expected);
        }
    }

    #[test]
    fn password_escape_reports_user_cancellation_and_wipes_input() {
        let mut s = OverlayState::new(Scene::Secret);
        s.theme.animation = false;
        s.report_password_cancellation = true;
        s.secret.insert("fixture");
        let mut rt = rune::Runtime::new(s, view, OVERLAY_SIZE, rune::Env::new(true, 1.));
        rt.frame(0.);
        let (x, y) = rt.find("secret").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.02);
        rt.key(rune::KeyEvent::from(rune::Key::Escape));
        rt.frame(0.04);
        assert!(rt.state.secret.is_empty());
        assert!(matches!(
            rt.state.take_answer(),
            Some(crate::CredentialAnswer::Cancelled)
        ));
    }

    #[test]
    fn silent_password_input_has_no_visibility_control_and_retains_secure_editing() {
        let mut s = OverlayState::new(Scene::Secret);
        s.theme.animation = false;
        s.password_feedback = crate::PasswordFeedback::Silent;
        let mut rt = rune::Runtime::new(s, view, OVERLAY_SIZE, rune::Env::new(true, 1.));
        rt.frame(0.);
        assert!(rt.find("secret").is_some());
        assert!(rt.find("reveal-secret").is_none());
        assert!(rt.find("hide-secret").is_none());
        rt.state.secret.insert("fixture");
        rt.frame(0.);
        assert!(rt.find("reveal-secret").is_none());
        let (x, y) = rt.find("secret").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.02);
        rt.key(rune::KeyEvent::from(rune::Key::Enter));
        rt.frame(0.04);
        let Some(crate::CredentialAnswer::Secret(answer)) = rt.state.take_answer() else {
            panic!("expected secret")
        };
        assert!(answer.expose_secret(|value| value == "fixture"));
    }

    #[test]
    fn secret_metadata_stays_above_the_field_at_every_font_size() {
        for size in 8..=20 {
            for label in ["", "PIN"] {
                let mut s = OverlayState::new(Scene::Secret);
                s.theme.animation = false;
                s.theme.font_size = size as f32;
                s.theme.width = 420.;
                s.secret_label = label.into();
                s.details = "Enter passphrase for test key".into();
                s.keyboard.layout = Some("Japanese".into());
                s.keyboard.method = Some(keyboard::InputMethod::Direct);
                let mut rt = rune::Runtime::new(s, view, OVERLAY_SIZE, rune::Env::new(true, 1.));
                rt.frame(0.);
                let (_, field_y) = rt.find("secret").unwrap();
                let (_, details_y) = rt.find("details").unwrap();
                let (badge_x, badge_y) = rt.find("input-method").unwrap();
                let (_, eye_y) = rt.find("reveal-secret").unwrap();
                if label.is_empty() {
                    let (toggle_x, header_y) = rt.find("collapse-toggle").unwrap();
                    assert!(
                        (badge_y - header_y).abs() < 1.,
                        "font {size}: badge {badge_y}, header {header_y}"
                    );
                    assert!(badge_x < toggle_x && badge_y < details_y);
                    assert!(rt.find("keyboard").unwrap().1 < details_y);
                    assert!(
                        field_y - details_y < 44.,
                        "font {size}: field {field_y}, details {details_y}"
                    );
                } else {
                    let (_, label_y) = rt.find("secret-label").unwrap();
                    assert!((badge_y - label_y).abs() < 1.);
                    assert!(badge_y < field_y - 20.);
                }
                assert!((eye_y - field_y).abs() < 1.);
                assert!(eye_y < OVERLAY_SIZE.1 - 30.);
            }
        }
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
