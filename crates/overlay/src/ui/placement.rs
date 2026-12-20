use keyveil_core::{
    Overlay, Theme,
    monitors::{ResolvedOverlay, Snapshot},
};

/// Keep the selected output stable while the user changes focus.
pub(super) struct Placement {
    pub policy: Overlay,
    theme: Theme,
}
impl Placement {
    fn new(mut policy: Overlay, theme: Theme, initial: &Snapshot) -> Self {
        if policy.output.is_none()
            && (policy.follow_active_output
                || policy.hide_on_fullscreen
                || !policy.monitors.is_empty())
        {
            policy.output = initial.focused_output.clone();
        }
        policy.follow_active_output = false;
        Self { policy, theme }
    }
    pub fn resolve(&self, snapshot: &Snapshot) -> ResolvedOverlay {
        self.policy.resolve(snapshot, &self.theme)
    }
}

impl Placement {
    pub fn prepare(policy: Overlay, state: &mut super::OverlayState) -> Self {
        let snapshot = if policy.follow_active_output
            || policy.hide_on_fullscreen
            || !policy.monitors.is_empty()
        {
            Snapshot::current().unwrap_or_default()
        } else {
            Snapshot::default()
        };
        let placement = Self::new(policy, state.theme.clone(), &snapshot);
        let resolved = placement.resolve(&snapshot);
        state.theme.scale = resolved.scale;
        state.theme.width = resolved.width;
        state.theme.font_size = resolved.font_size;
        state.event(super::Event::Hidden(resolved.hidden));
        placement
    }

    pub fn monitored(&self) -> bool {
        self.policy.hide_on_fullscreen || !self.policy.monitors.is_empty()
    }
    pub fn monitor(self, overlay: super::Panel, stop: std::sync::mpsc::Receiver<()>, secret: bool) {
        if !self.monitored() && !secret {
            return;
        }
        std::thread::spawn(move || {
            use std::sync::mpsc::RecvTimeoutError;
            let fcitx = secret
                .then(super::keyboard::Fcitx::connect)
                .and_then(Result::ok);
            while let Err(RecvTimeoutError::Timeout) =
                stop.recv_timeout(std::time::Duration::from_millis(250))
            {
                let result = self
                    .monitored()
                    .then(|| self.resolve(&Snapshot::current().unwrap_or_default()));
                let layout = secret
                    .then(keyveil_core::monitors::layout::current)
                    .and_then(Result::ok)
                    .flatten();
                let method = fcitx.as_ref().and_then(super::keyboard::Fcitx::current);
                let handle = overlay.clone();
                overlay.update_if(move |state, _| {
                    if state.closed || state.output_lost {
                        return false;
                    }
                    let changed = state.scene == super::Scene::Secret
                        && !state.hidden
                        && state.expanded()
                        && (state.keyboard.layout != layout || state.keyboard.method != method);
                    if changed {
                        state.keyboard.layout = layout;
                        state.keyboard.method = method;
                    }
                    let Some(result) = result else { return changed };
                    let resized = state.theme.scale != result.scale
                        || state.theme.width != result.width
                        || state.theme.font_size != result.font_size;
                    if resized {
                        state.invalidate_presentation();
                        state.theme.scale = result.scale;
                        state.theme.width = result.width;
                        state.theme.font_size = result.font_size;
                        handle.resize(super::overlay_size(&state.theme));
                    }
                    if state.hidden == result.hidden {
                        return resized || changed;
                    }
                    state.event(super::Event::Hidden(result.hidden));
                    if result.hidden {
                        handle.hide();
                    } else {
                        handle.show();
                    }
                    true
                });
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focused_output_is_frozen_until_request_ends() {
        let policy = Overlay {
            follow_active_output: true,
            hide_on_fullscreen: true,
            ..Default::default()
        };
        let mut snapshot = Snapshot {
            focused_output: Some("A".into()),
            outputs: [("A".into(), Some(false)), ("B".into(), Some(true))].into(),
        };
        let placement = Placement::new(policy, Theme::default(), &snapshot);
        snapshot.focused_output = Some("B".into());
        assert_eq!(placement.resolve(&snapshot).output.as_deref(), Some("A"));
        assert!(!placement.resolve(&snapshot).hidden);
        snapshot.outputs.insert("A".into(), Some(true));
        assert!(placement.resolve(&snapshot).hidden);
        snapshot.outputs.remove("A");
        assert!(placement.resolve(&snapshot).hidden);
        snapshot.outputs.insert("A".into(), Some(false));
        assert!(!placement.resolve(&snapshot).hidden);
    }
}
