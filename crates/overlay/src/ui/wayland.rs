//! Wayland layer-shell uses Rune's host for input, layout, and presentation feedback.
//! Intercept initial configure before Rune attaches its synchronous GPU renderer.
mod host;
mod paint;

use super::OverlayState;
use paint::Paint;
use rune_host::{
    overlay::{
        Backing, Live, OverlayHost,
        after_presented::StagedFrameWait,
        frame,
        layer_configure::{self, Effect, Event},
    },
    platform::layer_shell_machine::readiness::CloseKind,
    window::AnyHost,
};
use rune_window::event_loop::ActiveEventLoop;
use std::{
    cell::LazyCell,
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};

pub(super) fn install(app: &mut rune::App<OverlayState>) -> Option<Arc<AtomicBool>> {
    let pending = app.overlays.pop()?;
    let exclusive = Arc::new(AtomicBool::new(false));
    app.overlays.push(Box::new(Layer {
        paint: None,
        host: pending.into_overlay_host(),
        instance: LazyCell::default(),
        blocked: None,
        exclusive: exclusive.clone(),
    }));
    Some(exclusive)
}

struct Layer {
    paint: Option<Paint>,
    host: OverlayHost,
    instance: LazyCell<rune_gpu::Instance>,
    blocked: Option<Instant>,
    exclusive: Arc<AtomicBool>,
}

impl Layer {
    fn deadline(&self) -> Option<Instant> {
        self.host
            .wake_deadline()
            .into_iter()
            .chain(
                self.blocked
                    .map(|_| Instant::now() + Duration::from_millis(8)),
            )
            .min()
    }

    fn turn(&mut self, el: &ActiveEventLoop) -> bool {
        match self.draw(el) {
            Ok(more) => more,
            Err(reason) => {
                self.paint = None;
                self.blocked = None;
                self.host.core.surface_refused(&mut *self.host.app, reason);
                false
            }
        }
    }

    fn draw(&mut self, el: &ActiveEventLoop) -> Result<bool, String> {
        if self.host.core.has_pending_layer() {
            self.paint = None;
            self.blocked = None;
            self.configure()?;
            if self.host.core.has_pending_layer() {
                return Ok(false);
            }
        }
        // Rune dispatches input, resize and feedback before its GPU draw gate.
        // With no renderer attached the gate returns before acquiring a texture.
        let more = self.host.about_to_wait(el);
        let (core, app) = (&mut self.host.core, &mut *self.host.app);
        let Some(live) = core.surface.live_mut() else {
            self.paint = None;
            self.blocked = None;
            return Ok(more);
        };
        let Some(paint) = &mut self.paint else {
            return Ok(more);
        };
        let Backing::Layer(layer) = &mut live.backing else {
            return Ok(more);
        };
        let scale = layer.current_scale();
        let size = scale.buffer_size(core.at.size, rune_host::window::max_surface_dim(None));
        if (live.config.width, live.config.height) != size
            || live.scale != scale.as_f32()
            || app.rt().window_viewport() != core.at.size
        {
            layer.stage_scale_and_size(core.at.size, scale);
            (live.config.width, live.config.height) = size;
            live.scale = scale.as_f32();
            app.rt_mut().set_viewport(core.at.size, live.scale);
            core.dirty = true;
        }
        let redraw = !core.idle
            || core.dirty
            || app.rt().has_input_waiting()
            || app.rt().has_pending_after_presented()
            || core.after_committed.has_waiting_commit();
        // Preserve Rune's bounded resize wait when a covered layer no longer
        // receives frame callbacks. Otherwise wait for the compositor.
        match core.poll_staged_frame_wait(false, redraw, Instant::now()) {
            StagedFrameWait::DrawPastFrame => {}
            StagedFrameWait::CommitBufferless => {
                core.commit_staged_live_layer_geometry_only();
                return Ok(more);
            }
            _ if core.frameless() || core.wayland_resize.is_pending() => return Ok(more),
            _ => {}
        }
        if !redraw {
            core.commit_staged_live_layer_on_rest();
            return Ok(more);
        }
        let (animating, _) = frame::step(app, &mut core.clock, Instant::now(), false);
        let _ = app.rt_mut().take_urgent_frame();
        let _ = app.rt_mut().take_hold_frame();
        core.reset_frame_hold();
        core.take_window_requests(app.rt_mut());
        core.sync_drop_feedback(app.rt_mut());
        core.clipboard.flush_core(app.rt_mut());
        core.sync_ime(app);
        if !paint.present(&mut self.host)? {
            let start = self.blocked.get_or_insert_with(Instant::now);
            if start.elapsed() >= Duration::from_secs(1) {
                return Err("Wayland shared-memory buffers unavailable".into());
            }
            return Ok(false);
        }
        self.blocked = None;
        let (core, app) = (&mut self.host.core, &mut *self.host.app);
        let now = Instant::now();
        core.clock.presented_core(app.rt_mut(), now);
        app.rt_mut().interaction_presented(now, None);
        core.note_presented(now);
        core.meter.presented();
        if let Some(live) = core.surface.live_mut() {
            live.presented_once = true;
        }
        core.dirty = false;
        core.idle = frame::idle_after(app.rt(), animating, None);
        core.runtime_idle = core.idle;
        Ok(more || frame::wants_more(core.idle, core.awaiting_layer_frame()))
    }

    fn configure(&mut self) -> Result<(), String> {
        let (core, app) = (&mut self.host.core, &mut *self.host.app);
        let pending = &mut core.pending_layer;
        let Some(layer) = pending.layer_mut() else {
            return Ok(());
        };
        let changes = layer.dispatch();
        if let Some(kind) = changes.closed {
            let reason = layer.close_reason().map(str::to_owned);
            core.cancel_pending_layer();
            match kind {
                CloseKind::Closed => core.layer_closed(app, reason.as_deref()),
                CloseKind::OutputGone => core.layer_output_gone(app),
            }
            return Ok(());
        }
        if !layer.is_configured() {
            if let Some(scale) = changes.scale {
                let _ = layer_configure::step(&mut pending.phase, Event::Scale(scale));
            }
            return Ok(());
        }
        let (width, height) = changes.size.unwrap_or_default();
        let event = Event::Configured {
            width,
            height,
            scale: changes.scale,
        };
        let Some(Effect::Attach {
            width,
            height,
            scale,
        }) = layer_configure::step(&mut pending.phase, event)
            .into_iter()
            .next()
        else {
            return Err("unexpected Wayland layer configuration".into());
        };
        let mut layer = pending.layer.take().ok_or("missing Wayland layer")?;
        if width > 0 {
            core.at.size.0 = width as f32;
        }
        if height > 0 {
            core.at.size.1 = height as f32;
        }
        layer.apply_scale_and_size(core.at.size, scale);
        let (width, height) =
            scale.buffer_size(core.at.size, rune_host::window::max_surface_dim(None));
        // Live requires a surface even for input and scale handling. Leave it
        // unconfigured: no device, swapchain, shader or pipeline is created.
        let (display, window) = layer.raw_handles();
        // SAFETY: Live drops surface before its backing. Rune's event loop owns
        // the display until all overlays have released their Wayland surfaces.
        let surface = unsafe {
            self.instance
                .create_surface_unsafe(rune_gpu::SurfaceTargetUnsafe::RawHandle {
                    raw_display_handle: Some(display),
                    raw_window_handle: window,
                })
        }
        .map_err(|e| e.to_string())?;
        app.rt_mut().a11y_deactivate();
        let wake = core
            .shared
            .wake
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let a11y = wake
            .and_then(|wake| rune_host::a11y_host::Adapter::windowless(core.wrap_a11y_wake(wake)));
        if a11y.is_none() {
            core.a11y_woken = None;
        }
        let live = Live {
            a11y,
            wayland_backdrop: None,
            wayland_present: None,
            wayland_present_probed: false,
            poll_pace: Default::default(),
            alpha: None,
            surface,
            config: rune_gpu::SurfaceConfiguration {
                usage: rune_gpu::TextureUsages::RENDER_ATTACHMENT,
                format: rune_gpu::TextureFormat::Bgra8Unorm,
                color_space: Default::default(),
                width,
                height,
                present_mode: Default::default(),
                desired_maximum_frame_latency: 1,
                alpha_mode: rune_gpu::CompositeAlphaMode::PreMultiplied,
                view_formats: vec![],
            },
            damage: Default::default(),
            present_damage: None,
            presented_once: false,
            backing: Backing::Layer(Box::new(layer)),
            scale: scale.as_f32(),
        };
        self.paint = Some(Paint::new(&live)?);
        let rt = app.rt_mut();
        rt.transparent = true;
        rune_host::overlay::surface::apply_attached_cpu_renderer(rt);
        rune_host::render::cpu_boot::attach_text(&mut rt.text.atlas);
        rt.set_viewport(core.at.size, live.scale);
        core.surface.made(live);
        let shown = core.presence.shown();
        core.ready(app, shown);
        if shown {
            core.resume_live(app);
            core.settle_before_reveal(app.rt_mut());
            for input in changes.input {
                core.surface_input(app, input);
            }
            core.sync_layer_secure_focus(app.rt());
            core.dirty = true;
        }
        Ok(())
    }
}

#[test]
fn install_requires_a_registered_panel() {
    let spec = rune::AppSpec::new(
        "test",
        super::OVERLAY_SIZE,
        || OverlayState::new(super::Scene::Touch),
        super::view,
    );
    let mut app = rune::App::new(spec).windowless();
    assert!(install(&mut app).is_none());
}
