use super::{Event, OverlayState, Scene, overlay_size, overlay_spec, show_unfocused};
use rune::{DisplayTarget, KeyPolicy, OverlayHandle, PresentedOutcome, Tx};
use std::sync::{Arc, Mutex};

type Surface = OverlayHandle<OverlayState>;

// Rune fixes the keyboard policy at surface creation. Only the visible surface
// owns the request, including its non-cloneable secret and launch permit.
#[derive(Clone)]
pub struct Panel {
    normal: Surface,
    exclusive: Surface,
    active: Arc<Mutex<bool>>,
}

impl Panel {
    pub(super) fn new(
        app: &mut rune::App<OverlayState>,
        state: OverlayState,
        target: DisplayTarget,
    ) -> Self {
        let mut normal = overlay_spec(state.scene, &state.theme);
        normal.options.display = target.clone();
        let mut exclusive = overlay_spec(state.scene, &state.theme);
        exclusive.options.display = target;
        exclusive.options.keys = KeyPolicy::Exclusive;
        exclusive.options.prewarm = false;
        Self {
            normal: app.overlay(normal, state),
            exclusive: app.overlay(exclusive, inactive()),
            active: Default::default(),
        }
    }

    fn surface(&self, exclusive: bool) -> &Surface {
        if exclusive {
            &self.exclusive
        } else {
            &self.normal
        }
    }

    pub fn update_if(&self, f: impl FnOnce(&mut OverlayState, &mut Tx) -> bool + Send + 'static) {
        let active = self.active.lock().unwrap();
        let exclusive = *active;
        let panel = self.clone();
        self.surface(exclusive).update_if(move |state, tx| {
            // A preceding update can have moved the request since enqueue.
            if *panel.active.lock().unwrap() != exclusive {
                panel.update_if(f);
                return false;
            }
            let changed = f(state, tx);
            if exclusive
                && *panel.active.lock().unwrap()
                && (state.collapsed || state.hidden || !interactive(state.scene))
            {
                panel.switch(state, false);
            } else if exclusive && state.closed {
                panel.exclusive.release_keys();
            }
            changed
        });
    }

    pub fn update(&self, f: impl FnOnce(&mut OverlayState, &mut Tx) + Send + 'static) {
        self.update_if(move |s, tx| {
            f(s, tx);
            true
        });
    }

    pub fn after_presented(
        &self,
        f: impl FnOnce(&mut OverlayState, PresentedOutcome, &mut Tx) + Send + 'static,
    ) {
        self.update(move |_, tx| tx.after_presented(f));
    }

    fn switch(&self, state: &mut OverlayState, exclusive: bool) {
        let mut active = self.active.lock().unwrap();
        let old = self.surface(*active);
        old.release_keys();
        old.hide();
        state.invalidate_presentation();
        state.mapped = false;
        let next = self.surface(exclusive);
        let visible = !state.hidden;
        next.resize(overlay_size(&state.theme));
        let request = std::mem::replace(state, inactive());
        next.update(move |s, _| *s = request);
        *active = exclusive;
        if exclusive {
            next.show();
            let handle = next.clone();
            next.after_presented(move |s, outcome, tx| {
                if s.hidden || s.closed || s.collapsed {
                    return;
                }
                if !outcome.is_presented() {
                    s.event(Event::Close);
                    return;
                }
                s.mapped = true;
                take_keys(&handle, s, tx);
                tx.wake_after(std::time::Duration::ZERO);
            });
        } else if visible {
            show_unfocused(next);
        }
    }

    pub(super) fn remap(&self, state: &mut OverlayState) {
        if *self.active.lock().unwrap() {
            self.switch(state, false);
        } else {
            self.show();
        }
    }
    pub(super) fn show(&self) {
        show_unfocused(&self.normal);
    }
    pub(super) fn hide(&self) {
        let surface = self.surface(*self.active.lock().unwrap());
        surface.release_keys();
        surface.hide();
    }
    pub(super) fn resize(&self, size: (f32, f32)) {
        self.surface(*self.active.lock().unwrap()).resize(size);
    }
    pub(super) fn set_display(&self, target: DisplayTarget) {
        self.normal.set_display(target.clone());
        self.exclusive.set_display(target);
    }
    pub fn release_keys(&self) {
        self.normal.release_keys();
        self.exclusive.release_keys();
    }
    pub fn close(&self) {
        self.exclusive.release_keys();
        self.exclusive.close();
        self.normal.close();
    }
}

fn inactive() -> OverlayState {
    let mut state = OverlayState::new(Scene::Touch);
    state.hidden = true;
    state
}

pub(super) fn interactive(scene: Scene) -> bool {
    matches!(
        scene,
        Scene::Touch | Scene::Agent | Scene::Countdown | Scene::Secret | Scene::Confirm
    )
}

pub fn focus(panel: &Panel) {
    let handle = panel.clone();
    panel.update(move |state, tx| {
        if state.closed || state.hidden || !interactive(state.scene) {
            return;
        }
        state.event(Event::Focus);
        if *handle.active.lock().unwrap() {
            take_keys(&handle.exclusive, state, tx);
        } else {
            handle.switch(state, true);
        }
    });
}

fn take_keys(handle: &Surface, state: &OverlayState, tx: &mut Tx) {
    handle.request_keys();
    tx.focus(
        if state.scene == Scene::Secret {
            "secret"
        } else {
            "collapse-toggle"
        },
        true,
    );
}
