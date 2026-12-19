use crate::{Event, OverlayState};
use rune::{Drag, El, Phase};

pub(super) fn collapsible(header: El, state: &OverlayState) -> El {
    if state.collapsed || (state.details.is_empty() && state.command.is_empty()) {
        return header;
    }
    header
        .hit()
        .on_drag(|state: &mut OverlayState, drag: &mut Drag, tx| {
            if drag.phase == Phase::Up
                && !drag.cancelled()
                && drag.dy <= -16.
                && -drag.dy > drag.dx.abs()
                && !state.collapsed
            {
                state.event(Event::ToggleCollapse);
                tx.animated();
            }
        })
}
