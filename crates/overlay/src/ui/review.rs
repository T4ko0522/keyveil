use super::*;
use rune::{Span, TextStyle};

pub(super) const LOCATION_GAP: f32 = 3.;

pub(super) fn auth_hint(s: &OverlayState) -> Option<&'static str> {
    use keyveil_core::SudoAuthMode::*;
    if !matches!(s.scene, Scene::Agent | Scene::Countdown) && s.sudo_review.is_none() {
        return None;
    }
    Some(match (s.sudo_auth_mode?, s.japanese) {
        (Password, true) => "パスワード",
        (Password, false) => "Password",
        (Yubikey, _) => return None,
        (Either, true) => "パスワード または YubiKey",
        (Either, false) => "Password or YubiKey",
        (Both, true) => "パスワード ＋ YubiKey",
        (Both, false) => "Password + YubiKey",
    })
}

static FOLDER: rune::Icon = rune::Icon {
    name: "directory-icon",
    view: 24.,
    body: r#"<path d="M2 7V6Q2 4 4 4H9L12 7H20Q22 7 22 9V18Q22 20 20 20H4Q2 20 2 18ZM2 10H22" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"/>"#,
};
static BRANCH: rune::Icon = rune::Icon {
    name: "branch-icon",
    view: 24.,
    body: r#"<g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M6 3V15M6 15C6 11 18 16 18 9"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="6" r="3"/></g>"#,
};

pub(super) fn plan_color(tone: PlanTone) -> Color {
    Color::srgb(match tone {
        PlanTone::Plain => 0xd5d9e0,
        PlanTone::Source => 0x70d7ce,
        PlanTone::Warning => 0xffb66e,
        PlanTone::Target => 0xe3e9f2,
        PlanTone::Added => 0x84d9a2,
        PlanTone::Removed => 0xff8f9f,
        PlanTone::Muted => 0x939dad,
    })
}

fn selectable(
    key: &'static str,
    value: &str,
    font: TextStyle,
    color: Color,
    width: f32,
    spans: Vec<Span>,
) -> (El, f32, f32) {
    let (w, h) = rune::text::measure_with(
        value,
        &spans,
        font,
        Some(width),
        rune::text::RichLayoutOptions::new().wrap_anywhere(),
    );
    let label = rune::rich(value.to_owned(), spans)
        .key(key)
        .font(font)
        .color(color)
        .self_start()
        .max_w(width)
        .wrap_anywhere()
        .hit()
        .selectable(true);
    (label, w.ceil(), h.ceil())
}

fn location(s: &OverlayState, path: &str, font: TextStyle, width: f32) -> (El, f32) {
    let side = font.line_px();
    let field = |icon: &'static rune::Icon, key, label: &str, color| {
        let inset = side + 4.;
        let (value, w, h) = selectable(key, label, font, color, width - inset, vec![]);
        let field = row()
            .gap(4.)
            .child(rune::icon(icon, side).key(icon.name).color(color))
            .child(value);
        (field, w + inset, h.max(side))
    };
    let (folder, w, h) = field(&FOLDER, "directory", path, Color::srgb(0x7dbbff));
    let Some(git) = &s.git else {
        return (folder, h);
    };
    let lilac = Color::srgb(0xc7a6ff);
    let (branch, bw, bh) = field(&BRANCH, "branch", &git.branch, lilac);
    let mut context = row().gap(12.).child(folder);
    let mut total = w;
    let mut height = h;
    if !std::path::Path::new(path).ends_with(&git.repository) {
        let (repo, rw, rh) = selectable("repository", &git.repository, font, lilac, width, vec![]);
        if total + 12. + rw > width {
            context = col().child(context).child(repo);
            height += rh;
            total = width;
        } else {
            context = context.child(repo);
            total += 12. + rw;
        }
    }
    if total + 12. + bw <= width {
        (context.child(branch), height.max(bh))
    } else {
        (col().child(context).child(branch), height + bh)
    }
}

fn binary_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = "B";
    for next in ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if value < 1024. {
            break;
        }
        value /= 1024.;
        unit = next;
    }
    format!("{value:.1} {unit}")
}

fn elapsed_text(elapsed: std::time::Duration) -> String {
    let ms = elapsed.as_millis();
    let tenths = (ms + 50) / 100;
    let seconds = tenths / 10;
    match seconds {
        0 if ms < 1000 => format!("{ms}ms"),
        0..60 => format!("{seconds}.{}s", tenths % 10),
        60..3600 => format!("{}m {:02}s", seconds / 60, seconds % 60),
        _ => format!(
            "{}h {:02}m {:02}s",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        ),
    }
}

fn provider_row(provider: &ProviderSummary, font: TextStyle, fg: Color, width: f32) -> (El, f32) {
    const GAP: f32 = 12.;
    let mut fields = vec![selectable(
        "provider-note",
        &provider.note,
        font,
        fg,
        width,
        vec![],
    )];
    if let Some((added, removed)) = provider.size {
        let plus = format!("+{}", binary_size(added));
        let sizes = format!("{plus} / -{}", binary_size(removed));
        let spans = vec![
            Span::new(0, plus.len()).color(plan_color(PlanTone::Added)),
            Span::new(plus.len() + 3, sizes.len()).color(plan_color(PlanTone::Removed)),
        ];
        fields.push(selectable("provider-size", &sizes, font, fg, width, spans));
    }
    if let Some(elapsed) = provider.elapsed {
        let side = font.line_px();
        let inset = side + 4.;
        let (value, w, h) = selectable(
            "provider-elapsed",
            &elapsed_text(elapsed),
            font,
            fg,
            width - inset,
            vec![],
        );
        let clock = row()
            .gap(4.)
            .child(elapsed_icon(side).color(fg))
            .child(value);
        fields.push((clock, w + inset, h.max(side)));
    }
    // Keep each measurement together when it moves to the next line.
    let mut rows = col().key("provider-info");
    let mut line = row().gap(GAP);
    let (mut used, mut height, mut total) = (0., 0_f32, 0.);
    for (field, w, h) in fields {
        if used > 0. && used + w > width {
            rows = rows.child(line);
            total += height;
            line = row().gap(GAP);
            used = 0.;
            height = 0.;
        }
        line = line.child(field);
        used += w + GAP;
        height = height.max(h);
    }
    (rows.child(line), total + height)
}

pub(super) fn content(s: &OverlayState, font: TextStyle, fg: Color, width: f32) -> (El, f32) {
    let (impact, _, mut height) = selectable("details-text", &s.details, font, fg, width, vec![]);
    let mut column = col().w(width).child(impact);
    if let Some(path) = &s.directory {
        let (context, h) = location(s, path, font, width);
        column = column.child(context.mt(LOCATION_GAP));
        height += h + LOCATION_GAP;
    }
    if let Some(plan) = s.plan.as_ref().filter(|_| s.plan_open) {
        // Let the shrinking details viewport clip the rows before fading the last one.
        let transition = |element: El| {
            element
                .transition(rune::Transition::identity().fade_last(0.1))
                .transition_motion(rune::Anim::INSTANT, PANEL_SPRING)
        };
        let mut gap = 5.;
        if let Some(provider) = &plan.provider {
            let (header, h) = provider_row(provider, font, fg, width);
            column = column.child(transition(header.mt(gap)));
            height += h + gap;
            gap = 0.;
        }
        if plan.text.is_empty() {
            return (column, height);
        }
        let spans = plan
            .highlights
            .iter()
            .map(|(range, tone)| Span::new(range.start, range.end).color(plan_color(*tone)))
            .collect();
        let color = if s.provider_command.is_some() {
            fg
        } else {
            plan_color(PlanTone::Plain)
        };
        let (changes, _, h) = selectable("plan-text", &plan.text, font, color, width, spans);
        column = column.child(transition(changes.mt(gap)));
        height += h + gap;
    }
    (column, height)
}
