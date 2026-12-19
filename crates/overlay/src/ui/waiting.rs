use super::*;

pub fn indicators(s: &OverlayState, font: rune::TextStyle, fg: Color) -> El {
    let mut indicators = row().key("waiting-state").items_center().gap(6.);
    let Some(waiting) = s.waiting else {
        return indicators;
    };
    if s.scene == Scene::Touch && s.touch == Touch::Waiting {
        indicators = indicators.child(
            text(format!("{:.0}s", waiting.elapsed_seconds))
                .font(font)
                .color(fg)
                .key("touch-elapsed"),
        );
        if let Some(fraction) = waiting.remaining_fraction() {
            let points = (0..=48)
                .map(|i| {
                    let angle = std::f32::consts::TAU * fraction * i as f32 / 48.
                        - std::f32::consts::FRAC_PI_2;
                    [8. + 6. * angle.cos(), 8. + 6. * angle.sin()]
                })
                .collect::<Vec<_>>();
            indicators = indicators.child(
                rune::canvas(rune::Shape::new().stroke(points, 1.5, fg))
                    .size(16., 16.)
                    .key("touch-deadline"),
            );
        }
    }
    if waiting.queued > 0 {
        indicators = indicators.child(
            text(format!("+{}", waiting.queued))
                .font(font)
                .color(fg)
                .key("queued-count"),
        );
    }
    indicators
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deadline_ring_is_only_drawn_for_a_known_touch_deadline() {
        let mut state = OverlayState::new(Scene::Touch);
        state.waiting = Some(Waiting {
            queued: 2,
            elapsed_seconds: 15.,
            deadline_seconds: None,
        });
        let mut rt = rune::Runtime::new(state, view, OVERLAY_SIZE, rune::Env::new(true, 1.));
        rt.frame(0.);
        assert!(rt.find("queued-count").is_some());
        assert!(rt.find("touch-elapsed").is_some());
        assert!(rt.find("touch-deadline").is_none());
        rt.state.waiting.as_mut().unwrap().deadline_seconds = Some(60.);
        rt.invalidate();
        rt.frame(0.);
        assert!(rt.find("touch-deadline").is_some());
    }
}
