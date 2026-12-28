use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Weak, atomic::Ordering},
    time::Instant,
};

use rune::{
    Display, DisplayEvent, FontSmoothing, KeyPolicy, PrewarmEffects, ShaderSpec, WheelCurve,
};
use rune_host::{
    ClockChangeKind,
    overlay::{KeyRequest, OverlayHost, PendingOverlay},
    render::{Gpu, loss_latch::GpuLossLatch},
    window::{AnyHost, WakeEvent, WakeGate},
};
use rune_window::{
    event::{StartCause, WindowEvent},
    event_loop::ActiveEventLoop,
    window::WindowId,
};

use super::Layer;

type Waker = Arc<dyn Fn() + Send + Sync>;

macro_rules! delegate {
    (mut { $(fn $name:ident(&mut self $(, $arg:ident: $ty:ty)*) $(-> $ret:ty)?;)* }
     read { $(fn $read:ident(&self $(, $rarg:ident: $rty:ty)*) $(-> $rret:ty)?;)* }) => {
        $(fn $name(&mut self $(, $arg: $ty)*) $(-> $ret)? { self.host.$name($($arg),*) })*
        $(fn $read(&self $(, $rarg: $rty)*) $(-> $rret)? { self.host.$read($($rarg),*) })*
    };
}

impl PendingOverlay for Layer {
    delegate! { mut {
        fn set_app_wake_gate(&mut self, gate: WakeGate);
        fn set_virtual_file_dialogs(&mut self, enabled: bool);
        fn connect(&mut self, wake: Waker, frame_wake: Waker, slot_wake: Waker, gpu: Rc<RefCell<Weak<Gpu>>>);
        fn inherit_font_smoothing(&mut self, mode: FontSmoothing);
        fn inherit_wheel_glide(&mut self, on: bool);
        fn inherit_wheel_curve(&mut self, curve: WheelCurve);
        fn inherit_wheel_line(&mut self, points: Option<f32>);
        fn inherit_trackpad_momentum(&mut self, on: bool);
        fn inherit_in_window_popup_menus(&mut self, enabled: bool);
        fn set_prewarm_effects(&mut self, effects: PrewarmEffects);
        fn inherit_prewarm_shaders(&mut self, specs: &[ShaderSpec]);
        fn set_gpu_loss_latch(&mut self, latch: Option<Arc<GpuLossLatch>>);
        } read { fn opens_at_launch(&self) -> bool; }
    }
    fn into_overlay_host(self: Box<Self>) -> OverlayHost {
        self.host
    }
}

impl AnyHost for Layer {
    delegate! { mut {
        fn new_events(&mut self, el: &ActiveEventLoop, cause: StartCause);
        fn resumed(&mut self, el: &ActiveEventLoop);
        fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent);
        fn pointer_motion(&mut self, dx: f64, dy: f64);
        fn turn_ends(&mut self, el: &ActiveEventLoop, now: Instant);
        fn reconcile_wayland_flash(&mut self, el: &ActiveEventLoop, mode: rune_host::platform::wayland::flash::FlashReconcile) -> bool;
        fn primary_selection_lost(&mut self);
        fn primary_text_wanted(&mut self, source: u64) -> bool;
        fn prepare_session_lock_app_wake(&mut self) -> bool;
        fn cancel_menus(&mut self);
        fn poll_file_dialog(&mut self);
        fn sync_file_dialog_suspension(&mut self, el: &ActiveEventLoop, active: bool);
        fn invalidate_dormant_clock_memos(&mut self);
        fn clock_change(&mut self, el: &ActiveEventLoop, kind: ClockChangeKind);
        fn displays_changed(&mut self, el: &ActiveEventLoop, event: &DisplayEvent, displays: &[Display]);
        fn active_space_changed(&mut self, el: &ActiveEventLoop);
        fn apply_pending(&mut self, el: &ActiveEventLoop);
        } read {
        fn owns(&self, id: WindowId) -> bool;
        fn finished(&self) -> bool;
        fn has_live_wayland_layer(&self) -> bool;
        fn has_pending_platform_events(&self) -> bool;
        fn keeps_loop(&self) -> bool;
        fn has_active_file_dialog(&self) -> bool;
        fn wants_clock_watch(&self) -> bool;
        fn wants_display_watch(&self) -> bool;
        fn wants_active_space_watch(&self) -> bool;
        }
    }
    fn user_event(&mut self, el: &ActiveEventLoop, event: WakeEvent) {
        // Rune snapshots key requests before running queued state updates. Choose
        // the mode for this Take on the existing layer, leaving the initial map
        // policy and Rune's focus, presentation and watchdog handling intact.
        let core = &mut self.host.core;
        if matches!(event, WakeEvent::App(_))
            && core.options.keys == KeyPolicy::OnDemand
            && core
                .shared
                .requests
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .keys
                == Some(KeyRequest::Take)
            && let Some(layer) = core.active_layer_mut()
        {
            layer.options.keys = if self.exclusive.load(Ordering::Relaxed) {
                KeyPolicy::Exclusive
            } else {
                KeyPolicy::OnDemand
            };
        }
        self.host.user_event(el, event);
    }
    fn wake_deadline(&self) -> Option<Instant> {
        self.deadline()
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) -> bool {
        self.turn(el)
    }
    fn release_wayland_surface(&mut self) {
        self.paint = None;
        self.host.release_wayland_surface();
    }
    fn vanish(&mut self) {
        self.paint = None;
        self.host.vanish();
    }
    fn terminate(&mut self) {
        self.paint = None;
        self.host.terminate();
    }
    fn as_inspect_overlay(&mut self) -> Option<&mut OverlayHost> {
        self.host.as_inspect_overlay()
    }
    fn as_inspect_overlay_ref(&self) -> Option<&OverlayHost> {
        self.host.as_inspect_overlay_ref()
    }
}
