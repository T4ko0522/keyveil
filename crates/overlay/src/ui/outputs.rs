use super::{OverlayState, show_unfocused};
use rune::{Display, DisplayEvent, DisplayTarget, OverlayHandle};

fn needs_show(previous: Option<&DisplayTarget>, next: &DisplayTarget, removed: bool) -> bool {
    // With compositor placement Rune cannot tell us which output hosted the layer.
    previous != Some(next) || (removed && *next == DisplayTarget::Primary)
}

pub(super) fn watch(
    overlay: OverlayHandle<OverlayState>,
    initial: DisplayTarget,
    monitored: bool,
    resolve: impl Fn(&[Display]) -> DisplayTarget,
) -> impl FnMut(&DisplayEvent, &[Display]) {
    let mut current = Some(initial);
    move |event, displays| {
        if displays.is_empty() {
            current = None;
            overlay.update(|state, _| {
                state.output_lost = true;
                state.event(crate::Event::Hidden(true));
            });
            return;
        }
        let next = resolve(displays);
        let removed = matches!(event, DisplayEvent::Removed(_));
        if !needs_show(current.as_ref(), &next, removed) {
            return;
        }
        current = Some(next.clone());
        let handle = overlay.clone();
        overlay.update_if(move |state, _| {
            if !state.closed {
                state.output_lost = false;
                state.invalidate_presentation();
                if monitored {
                    state.event(crate::Event::Hidden(true));
                    handle.hide();
                } else {
                    state.event(crate::Event::Hidden(false));
                }
                handle.set_display(next);
                // Output removal hides the layer. Retargeting alone does not restore it.
                if !state.hidden {
                    show_unfocused(&handle);
                }
            }
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::DisplayTarget::{Id, Primary};

    #[test]
    fn remap_after_loss_and_reconnection_but_not_scale_changes() {
        let pinned = Id(rune::DisplayId::from_raw(7));
        assert!(needs_show(Some(&pinned), &Primary, true));
        assert!(needs_show(Some(&Primary), &pinned, false));
        assert!(needs_show(None, &Primary, false));
        assert!(needs_show(Some(&Primary), &Primary, true));
        assert!(!needs_show(Some(&pinned), &pinned, true));
        assert!(!needs_show(Some(&pinned), &pinned, false));
        assert!(!needs_show(Some(&Primary), &Primary, false));
    }
}
