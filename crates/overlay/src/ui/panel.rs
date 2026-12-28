use super::{Event, OverlayState, Scene, Theme, overlay_size, view};
use rune::{DisplayTarget, KeyPolicy, OverlayHandle, PresentedOutcome, Tx};
use std::sync::{Arc, Mutex};

type Surface = OverlayHandle<OverlayState>;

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
            keys: if interactive(scene) {
                rune::KeyPolicy::OnDemand
            } else {
                rune::KeyPolicy::None
            },
            follow_pointer: false,
            ..Default::default()
        })
}
fn show_unfocused(overlay: &Surface) {
    overlay.show();
    // Niri may focus an OnDemand layer at map time. Enable it only after mapping.
    overlay.release_keys();
    // A remap creates a fresh OnDemand surface. Rune skips key requests in
    // its creation turn, so release again on the next update before first paint.
    let keys = overlay.clone();
    overlay.update_if(move |state, _| {
        state.mapped = false;
        state.on_demand_keys = false;
        if !state.closed && !state.hidden {
            keys.release_keys();
        }
        false
    });
    let handle = overlay.clone();
    overlay.after_presented(move |state, outcome, tx| {
        if outcome.is_presented() && !state.closed && !state.hidden {
            state.mapped = true;
            sync_on_demand(&handle, state);
        } else if !state.mapped && !state.hidden {
            state.event(Event::Close);
        }
        tx.wake_after(std::time::Duration::ZERO);
    });
}

// Hyprland can focus an on-demand layer as soon as the pointer enters it.
// Peeking expands the contents but must leave keyboard input with the application.
fn wants_on_demand(state: &OverlayState) -> bool {
    state.mapped
        && !state.closed
        && !state.hidden
        && !state.collapsed
        && interactive(state.scene)
        && (state.operation.is_none() || state.scene == Scene::Secret)
}

// Hyprland 0.57 can deliver a stationary click without keyboard focus.
// Mapping the OnDemand layer again after that click gives it focus. Hide
// and show must run in separate Rune updates or the requests coalesce.
fn remap_secret(surface: &Surface) {
    surface.hide();
    let handle = surface.clone();
    surface.update(move |state, _| {
        if state.closed || state.hidden {
            return;
        }
        if !wants_on_demand(state) || state.scene != Scene::Secret {
            show_unfocused(&handle);
            return;
        }
        handle.show();
        handle.after_presented(|state, result, tx| {
            if state.scene == Scene::Secret && wants_on_demand(state) {
                if result.is_presented() {
                    tx.focus("secret", true);
                } else {
                    state.event(Event::Close);
                }
            }
        });
    });
}

fn sync_on_demand(surface: &Surface, state: &mut OverlayState) {
    let enabled = wants_on_demand(state);
    if state.on_demand_keys != enabled {
        state.on_demand_keys = enabled;
        if enabled {
            surface.request_keys();
        } else {
            surface.release_keys();
        }
    }
}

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
        // A Polkit notice can turn into an input on this same surface.
        if state.await_delivery && matches!(state.scene, Scene::Information | Scene::Error) {
            normal.options.keys = KeyPolicy::OnDemand;
        }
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

    // A failed switch may have moved the secret or launch permit already.
    // Discard both queues rather than guessing which surface owns the request.
    fn selection(&self) -> Option<std::sync::MutexGuard<'_, bool>> {
        match self.active.lock() {
            Ok(active) => Some(active),
            Err(error) => {
                drop(error);
                self.close();
                None
            }
        }
    }

    fn is_exclusive(&self) -> Option<bool> {
        Some(*self.selection()?)
    }

    pub fn update_if(&self, f: impl FnOnce(&mut OverlayState, &mut Tx) -> bool + Send + 'static) {
        let Some(active) = self.selection() else {
            return;
        };
        let exclusive = *active;
        let panel = self.clone();
        self.surface(exclusive).update_if(move |state, tx| {
            // A preceding update can have moved the request since enqueue.
            let Some(current) = panel.is_exclusive() else {
                return false;
            };
            if current != exclusive {
                panel.update_if(f);
                return false;
            }
            let sudo_input = state.sudo_review.is_some();
            let changed = f(state, tx);
            let pressed = std::mem::take(&mut state.remap_on_press);
            let Some(current) = panel.is_exclusive() else {
                return false;
            };
            // Return the keyboard when the response is handed to sudo. The
            // next execution frame must be presented on the normal surface.
            let answered = sudo_input && state.sudo_review.is_none();
            if exclusive
                && current
                && (answered || state.collapsed || state.hidden || !interactive(state.scene))
            {
                panel.switch(state, false);
            } else if exclusive && state.closed {
                panel.exclusive.release_keys();
            } else if !exclusive && !current {
                sync_on_demand(&panel.normal, state);
                if pressed && state.scene == Scene::Secret && wants_on_demand(state) {
                    remap_secret(&panel.normal);
                }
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
        let Some(mut active) = self.selection() else {
            return;
        };
        let old = self.surface(*active);
        old.release_keys();
        old.hide();
        state.invalidate_presentation();
        state.mapped = false;
        state.on_demand_keys = false;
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
        match self.is_exclusive() {
            Some(true) => self.switch(state, false),
            Some(false) => self.show(),
            None => (),
        }
    }
    pub(super) fn show(&self) {
        show_unfocused(&self.normal);
    }
    pub(super) fn hide(&self) {
        let Some(exclusive) = self.is_exclusive() else {
            return;
        };
        let surface = self.surface(exclusive);
        surface.release_keys();
        surface.hide();
    }
    pub(super) fn resize(&self, size: (f32, f32)) {
        if let Some(active) = self.selection() {
            self.surface(*active).resize(size);
        }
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
        self.release_keys();
        self.exclusive.close();
        self.normal.close();
    }
}

fn inactive() -> OverlayState {
    let mut state = OverlayState::new(Scene::Touch);
    state.hidden = true;
    state
}

fn interactive(scene: Scene) -> bool {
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
        match handle.is_exclusive() {
            Some(true) => take_keys(&handle.exclusive, state, tx),
            Some(false) => handle.switch(state, true),
            None => (),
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

#[test]
fn peeking_never_enables_keyboard_input_until_explicit_expansion() {
    for scene in [Scene::Agent, Scene::Secret, Scene::Confirm] {
        let mut state = OverlayState::new(scene);
        assert!(!wants_on_demand(&state));
        state.mapped = true;
        assert!(wants_on_demand(&state));
        state.event(Event::ToggleCollapse);
        assert!(!wants_on_demand(&state));
        state.event(Event::Hover(true));
        assert!(state.expanded());
        assert!(!wants_on_demand(&state));
        state.event(Event::ToggleCollapse);
        assert!(wants_on_demand(&state));
        state.event(Event::Hidden(true));
        assert!(!wants_on_demand(&state));
    }
}

#[test]
fn poisoned_surface_selection_discards_both_queues() {
    use std::sync::mpsc::{self, TryRecvError};
    let state = OverlayState::new(Scene::Secret);
    let spec = rune::AppSpec::new(
        "test",
        overlay_size(&state.theme),
        || OverlayState::new(Scene::Touch),
        view,
    );
    let mut app = rune::App::new(spec).windowless();
    let panel = Panel::new(&mut app, state, DisplayTarget::default());
    let (pending, rx) = mpsc::channel::<()>();
    for surface in [&panel.normal, &panel.exclusive] {
        let held = pending.clone();
        surface.update(move |_, _| drop(held));
    }
    drop(pending);
    assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
    let active = panel.active.clone();
    assert!(
        std::thread::spawn(move || {
            let _guard = active.lock().unwrap();
            panic!("interrupted surface switch");
        })
        .join()
        .is_err()
    );
    panel.update(|_, _| {});
    assert_eq!(rx.try_recv(), Err(TryRecvError::Disconnected));
}
