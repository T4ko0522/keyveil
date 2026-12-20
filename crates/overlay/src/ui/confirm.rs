use super::{Color, El, Event, OverlayState, control, el, row, text};

pub(super) const HEIGHT: f32 = 36.;
const GAP: f32 = 2.;
const ICON_SIZE: f32 = 18.;
const LABEL_GAP: f32 = 4.;
const CONTENT_INSET: f32 = 2. * 6. + ICON_SIZE + LABEL_GAP;

static CROSS: rune::Icon = rune::Icon {
    name: "keyveil-cancel",
    view: 24.,
    body: r#"<path d="M5 5L19 19M5 19L19 5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>"#,
};

pub(super) struct Confirmation {
    pub actions: El,
    pub details: String,
    pub inline_width: Option<f32>,
}

pub(super) fn actions(
    s: &OverlayState,
    width: f32,
    body_font: rune::TextStyle,
    animate: bool,
) -> Confirmation {
    let mut actions_width = GAP;
    let font = rune::TextStyle::new(s.theme.font_size, 500.);
    let mut details = s.details.clone();
    let mut action = |key: &'static str,
                      label: &str,
                      fallback: &'static str,
                      icon: &'static rune::Icon,
                      ink: Color,
                      press: fn(&mut OverlayState)| {
        let label = label.trim();
        let measure = |value| rune::text::measure(value, &[], font, None).0.ceil();
        let max_width = (width - GAP) / 2.;
        // Keep long agent-provided actions readable in the scrolling text.
        let title = if label.is_empty() {
            fallback
        } else if label.contains(['\n', '\r']) || measure(label) + CONTENT_INSET > max_width {
            if !details.is_empty() {
                details.push('\n');
            }
            details.push_str(&format!("{fallback}  {label}"));
            fallback
        } else {
            label
        };
        let w = (measure(title) + CONTENT_INSET).clamp(52., max_width);
        actions_width += w;
        control(
            el().key(key)
                .label(title.to_owned())
                .size(w, HEIGHT)
                .center()
                .child(
                    row()
                        .items_center()
                        .gap(LABEL_GAP)
                        .child(
                            rune::icon(icon, ICON_SIZE)
                                .key(format!("{key}-icon"))
                                .color(ink),
                        )
                        .child(
                            text(title.to_owned())
                                .key(format!("{key}-text"))
                                .color(Color::WHITE)
                                .font(font),
                        ),
                )
                .on_press(press),
            animate,
        )
    };
    let cancel = action(
        "cancel",
        &s.cancel_label,
        if s.japanese {
            "キャンセル"
        } else {
            "Cancel"
        },
        &CROSS,
        Color::srgb(0xff5263),
        |s| s.event(Event::Close),
    );
    let accept = action(
        "OK",
        &s.confirm_label,
        if s.japanese { "許可" } else { "Allow" },
        &super::CHECK,
        Color::srgb(0x32d74b),
        |s| s.submit_credential(),
    );
    let available = width - actions_width - 12.;
    let (text_width, text_height) = rune::text::measure(&details, &[], body_font, None);
    let inline_width =
        (!details.is_empty() && text_width.ceil() <= available && text_height.ceil() <= HEIGHT)
            .then_some(available);
    Confirmation {
        actions: row()
            .key("confirm-actions")
            .w(actions_width)
            .h(HEIGHT)
            .gap(GAP)
            .child(cancel)
            .child(accept),
        details,
        inline_width,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scene;

    #[test]
    fn long_custom_actions_remain_readable_in_the_prompt() {
        let mut state = OverlayState::new(Scene::Confirm);
        state.japanese = false;
        state.details = "Use this key?".into();
        state.confirm_label = "Proceed".into();
        state.cancel_label = "Reject this request\nand return to the application".into();
        let details = actions(&state, 340., rune::TextStyle::new(11., 400.), false).details;
        assert_eq!(
            details,
            "Use this key?\nCancel  Reject this request\nand return to the application"
        );
        state.confirm_label = "long action ".repeat(12);
        let details = actions(&state, 340., rune::TextStyle::new(11., 400.), false).details;
        assert!(details.contains(state.confirm_label.trim()));
    }
}
