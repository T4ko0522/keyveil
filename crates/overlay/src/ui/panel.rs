use super::{Event, OverlayState, Scene, Theme, overlay_size, view};
use rune::{DisplayTarget, KeyPolicy, OverlayHandle, PresentedOutcome, Tx};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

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
fn show_unfocused(panel: &Panel) {
    let overlay = &panel.surface;
    overlay.show();
    // Niri may focus an OnDemand layer at map time. Enable it only after mapping.
    overlay.release_keys();
    // A remap creates a fresh OnDemand surface. Rune skips key requests in
    // its creation turn, so release again on the next update before first paint.
    let keys = overlay.clone();
    overlay.update_if(move |state, _| {
        state.mapped = false;
        state.keys_enabled = false;
        if !state.closed && !state.hidden {
            keys.release_keys();
        }
        false
    });
    let handle = panel.clone();
    overlay.after_presented(move |state, outcome, tx| {
        if outcome.is_presented() && !state.closed && !state.hidden {
            state.mapped = true;
            handle.sync_keys(state, tx);
        } else if !state.mapped && !state.hidden {
            state.event(Event::Close);
        }
        tx.wake_after(std::time::Duration::ZERO);
    });
}

// Hyprland can focus an on-demand layer as soon as the pointer enters it.
// Peeking expands the contents but must leave keyboard input with the application.
fn wants_keys(state: &OverlayState) -> bool {
    state.mapped && accepts_keys(state)
}

fn accepts_keys(state: &OverlayState) -> bool {
    !state.closed
        && !state.hidden
        && !state.collapsed
        && interactive(state.scene)
        && (state.operation.is_none() || state.scene == Scene::Secret)
}

// Hyprland 0.57 can deliver a stationary click without keyboard focus.
// Mapping the OnDemand layer again after that click gives it focus. Hide
// and show must run in separate Rune updates or the requests coalesce.
fn remap_secret(panel: &Panel, state: &mut OverlayState) {
    state.mapped = false;
    state.keys_enabled = false;
    let surface = &panel.surface;
    surface.hide();
    let handle = panel.clone();
    surface.update(move |state, _| {
        if state.closed || state.hidden {
            return;
        }
        if !accepts_keys(state) || state.scene != Scene::Secret {
            show_unfocused(&handle);
            return;
        }
        handle.surface.show();
        let ready = handle.clone();
        handle.surface.after_presented(move |state, result, tx| {
            if state.closed || state.hidden {
                return;
            }
            if !result.is_presented() {
                state.event(Event::Close);
                return;
            }
            state.mapped = true;
            if state.scene == Scene::Secret && accepts_keys(state) {
                state.keys_enabled = true;
                if ready.exclusive.load(Ordering::Relaxed) {
                    ready.surface.request_keys();
                }
                tx.focus("secret", true);
            } else {
                ready.surface.release_keys();
            }
        });
    });
}

#[derive(Clone)]
pub struct Panel {
    surface: Surface,
    exclusive: Arc<AtomicBool>,
}

impl Panel {
    pub(super) fn new(
        app: &mut rune::App<OverlayState>,
        state: OverlayState,
        target: DisplayTarget,
    ) -> Self {
        let mut spec = overlay_spec(state.scene, &state.theme);
        // A Polkit notice can turn into an input on this same surface.
        if state.await_delivery && matches!(state.scene, Scene::Information | Scene::Error) {
            spec.options.keys = KeyPolicy::OnDemand;
        }
        spec.options.display = target;
        let surface = app.overlay(spec, state);
        let exclusive = Arc::new(AtomicBool::new(false));
        super::wayland::install(app, exclusive.clone());
        Self { surface, exclusive }
    }

    fn sync_keys(&self, state: &mut OverlayState, tx: &mut Tx) {
        if !accepts_keys(state) {
            self.exclusive.store(false, Ordering::Relaxed);
        }
        let enabled = wants_keys(state);
        if state.keys_enabled == enabled {
            return;
        }
        state.keys_enabled = enabled;
        if !enabled {
            self.surface.release_keys();
        } else if self.exclusive.load(Ordering::Relaxed) {
            take_keys(&self.surface, state, tx);
        } else {
            self.surface.request_keys();
        }
    }

    pub fn update_if(&self, f: impl FnOnce(&mut OverlayState, &mut Tx) -> bool + Send + 'static) {
        let panel = self.clone();
        self.surface.update_if(move |state, tx| {
            let sudo_input = state.sudo_review.is_some();
            let changed = f(state, tx);
            // The review still accepts keys after AskPass ends. Reapply OnDemand
            // on the same surface even when keys_enabled stays true.
            let answered = sudo_input && state.sudo_review.is_none();
            if answered && panel.exclusive.swap(false, Ordering::Relaxed) && wants_keys(state) {
                panel.surface.request_keys();
            }
            panel.sync_keys(state, tx);
            if std::mem::take(&mut state.remap_on_press)
                && state.scene == Scene::Secret
                && wants_keys(state)
                && !panel.exclusive.load(Ordering::Relaxed)
            {
                remap_secret(&panel, state);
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

    pub(super) fn show(&self) {
        self.exclusive.store(false, Ordering::Relaxed);
        show_unfocused(self);
    }
    pub(super) fn hide(&self) {
        self.release_keys();
        self.surface.hide();
    }
    pub(super) fn resize(&self, size: (f32, f32)) {
        self.surface.resize(size);
    }
    pub(super) fn set_display(&self, target: DisplayTarget) {
        self.surface.set_display(target);
    }
    pub fn release_keys(&self) {
        self.exclusive.store(false, Ordering::Relaxed);
        self.surface.release_keys();
    }
    pub fn close(&self) {
        self.release_keys();
        self.surface.close();
    }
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
        if !accepts_keys(state) {
            return;
        }
        handle.exclusive.store(true, Ordering::Relaxed);
        // A focus request during startup is applied only after first presentation.
        if state.mapped {
            state.keys_enabled = true;
            take_keys(&handle.surface, state, tx);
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

#[cfg(test)]
fn input_panel() -> (Panel, rune_host::overlay::OverlayHost) {
    let mut state = OverlayState::new(Scene::Secret);
    state.mapped = true;
    state.keys_enabled = true;
    let spec = rune::AppSpec::new(
        "test",
        overlay_size(&state.theme),
        || OverlayState::new(Scene::Touch),
        view,
    );
    let mut app = rune::App::new(spec).windowless();
    let panel = Panel::new(&mut app, state, DisplayTarget::default());
    (panel, app.overlays.remove(0).into_overlay_host())
}

#[test]
fn focus_keeps_the_input_panel_mapped() {
    let (panel, mut host) = input_panel();
    focus(&panel);
    host.app.drain_updates();
    let requests = host.core.shared.requests.lock().unwrap();
    assert!(
        requests.visibility.is_none(),
        "focus must keep the current surface visible"
    );
    assert_eq!(requests.keys, Some(rune_host::overlay::KeyRequest::Take));
}

#[test]
fn ending_sudo_input_restores_on_demand_keys_without_remapping() {
    use rune_host::overlay::KeyRequest;
    let (panel, mut host) = input_panel();
    panel.update(|state, _| {
        state.scene = Scene::Agent;
        state.command = "sudo /bin/id".into();
        assert!(state.begin_sudo_password());
    });
    focus(&panel);
    host.app.drain_updates();
    assert!(panel.exclusive.load(Ordering::Relaxed));
    host.core.shared.requests.lock().unwrap().keys = None;
    panel.update(|state, _| state.end_sudo_password());
    host.app.drain_updates();
    let requests = host.core.shared.requests.lock().unwrap();
    assert!(!panel.exclusive.load(Ordering::Relaxed));
    assert_eq!(requests.keys, Some(KeyRequest::Take));
    assert!(requests.visibility.is_none());
}

#[test]
fn focus_during_click_remap_waits_for_the_new_surface() {
    use rune_host::overlay::KeyRequest;
    let (panel, mut host) = input_panel();
    panel.update(|s, _| s.remap_on_press = true);
    focus(&panel);
    host.app.drain_updates();
    let requests = std::mem::take(&mut *host.core.shared.requests.lock().unwrap());
    assert_ne!(requests.keys, Some(KeyRequest::Take));
    host.app.drain_updates();
    let presented = panel
        .surface
        .shared
        .after_presented
        .lock()
        .unwrap()
        .take()
        .pop()
        .unwrap();
    panel
        .surface
        .update(move |state, tx| presented(state, PresentedOutcome::Presented(None), tx));
    host.app.drain_updates();
    assert_eq!(
        host.core.shared.requests.lock().unwrap().keys,
        Some(KeyRequest::Take)
    );
    assert!(panel.exclusive.load(Ordering::Relaxed));
}

#[test]
fn collapsing_releases_exclusive_keys_and_reopening_stays_on_demand() {
    use rune_host::overlay::KeyRequest;
    let (panel, mut host) = input_panel();
    focus(&panel);
    host.app.drain_updates();
    assert!(panel.exclusive.load(Ordering::Relaxed));
    for request in [KeyRequest::Release, KeyRequest::Take] {
        panel.update(|state, _| state.event(Event::ToggleCollapse));
        host.app.drain_updates();
        assert_eq!(
            host.core.shared.requests.lock().unwrap().keys,
            Some(request)
        );
        assert!(!panel.exclusive.load(Ordering::Relaxed));
    }
}

#[test]
fn peeking_never_enables_keyboard_input_until_explicit_expansion() {
    for scene in [Scene::Agent, Scene::Secret, Scene::Confirm] {
        let mut state = OverlayState::new(scene);
        assert!(!wants_keys(&state));
        state.mapped = true;
        assert!(wants_keys(&state));
        state.event(Event::ToggleCollapse);
        assert!(!wants_keys(&state));
        state.event(Event::Hover(true));
        assert!(state.expanded());
        assert!(!wants_keys(&state));
        state.event(Event::ToggleCollapse);
        assert!(wants_keys(&state));
        state.event(Event::Hidden(true));
        assert!(!wants_keys(&state));
    }
}
