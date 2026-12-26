use rune_host::{
    frame::after_presented::{WaitKind, wayland_layer_wait},
    overlay::{Backing, Live, OverlayHost, input::native::window_hit_regions},
    platform::{
        cpu_frames::{Put, wayland::Frames},
        wayland::presentation::SurfacePresentation,
    },
    render::cpu_boot::{CpuPainter, Painted, Scene, Target},
    runtime::RuntimeCore,
};
use rune_window::raw_window_handle::{RawDisplayHandle, RawWindowHandle};

#[cfg(test)]
mod timing;

pub(super) struct Paint {
    frames: Frames,
    painter: CpuPainter,
    regions: Vec<[f32; 4]>,
    #[cfg(test)]
    feedback: Option<timing::Feedback>,
}

fn paint_threads((width, height): (u32, u32)) -> usize {
    // At normal height even the widest supported panel costs less CPU on one
    // thread. Larger buffers benefit from parallel rasterization at 360 Hz.
    if width <= 1240 && height <= crate::ui::OVERLAY_SIZE.1 as u32 {
        1
    } else {
        4
    }
}

fn damage(kept: bool, rects: &[[u32; 4]]) -> Put<'_> {
    if !kept {
        Put::All
    } else if rects.is_empty() {
        // Empty damage skips the commit, including any presentation request.
        // Retained pixels are identical, so only mark a single pixel for refresh.
        Put::Rects(&[[0, 0, 1, 1]])
    } else {
        Put::Rects(rects)
    }
}

// During reveal the card slides down from above the surface. Wayland
// regions are in logical surface coordinates, independent of buffer scale.
fn visible_region(rect: [f32; 4], (w, h): (f32, f32)) -> Option<[f32; 4]> {
    if !rect.into_iter().all(f32::is_finite) {
        return None;
    }
    let [left, top, right, bottom] = rect;
    let (left, top) = (left.max(0.), top.max(0.));
    let (right, bottom) = (right.min(w), bottom.min(h));
    (left < right && top < bottom).then_some([left, top, right, bottom])
}

fn paint_frame(
    painter: &mut CpuPainter,
    rt: &mut RuntimeCore,
    size: (u32, u32),
    mut target: Target<'_>,
) -> Result<Painted, String> {
    painter.fill_masks(&mut rt.text.atlas);
    let mut scene = Scene::new(&rt.instances, &rt.text.atlas, &rt.images, size, [0.0; 4])
        .lcd(false)
        .srgb_blend(rt.srgb_blend())
        .fade_stops(rt.fade_stops())
        .backdrop_filters(rt.backdrop_filters())
        .native_surfaces(!rt.surfaces.is_empty())
        .compositor(false)
        .font_smoothing(rt.font_smoothing());
    if !rt.spatial_nodes().is_empty() {
        scene = scene.spatial_nodes(rt.spatial_nodes());
    }
    let painted = painter
        .paint(&scene, &mut target)
        .map_err(|why| format!("CPU overlay cannot render: {why:?}"))?;
    painter.sync_resident_caches(&mut rt.text.atlas.resident_caches);
    Ok(painted)
}

impl Paint {
    pub(super) fn new(live: &Live) -> Result<Self, String> {
        let Backing::Layer(layer) = &live.backing else {
            return Err("CPU overlay requires a Wayland layer surface".into());
        };
        let (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(window)) =
            layer.raw_handles()
        else {
            return Err("invalid Wayland layer handles".into());
        };
        let size = (live.config.width, live.config.height);
        let frames = Frames::new(
            display.display.as_ptr(),
            window.surface.as_ptr(),
            size,
            true,
        )
        .ok_or("cannot initialize Wayland shared-memory buffers")?;
        Ok(Self {
            frames,
            painter: CpuPainter::new(paint_threads(size)),
            regions: Vec::new(),
            #[cfg(test)]
            feedback: timing::Feedback::attach(layer.raw_handles()),
        })
    }

    pub(super) fn present(&mut self, host: &mut OverlayHost) -> Result<bool, String> {
        let (core, app) = (&mut host.core, &mut host.app);
        let live = core
            .surface
            .live()
            .ok_or("overlay surface is unavailable")?;
        let size = (live.config.width, live.config.height);
        if !matches!(&live.backing, Backing::Layer(layer) if layer.can_present()) {
            return Err("Wayland layer surface is unavailable".into());
        }
        let previous = self.frames.painted_size();
        let Some(canvas) = self.frames.begin(size) else {
            return Ok(false);
        };
        if previous.is_some_and(|old| paint_threads(old) != paint_threads(size)) {
            self.painter = CpuPainter::new(paint_threads(size));
        } else if !canvas.kept {
            self.painter.forget();
        }
        let rt = app.rt_mut();
        let target = Target::with_stride(canvas.bytes, size.0, size.1, canvas.stride);
        let painted = paint_frame(&mut self.painter, rt, size, target)?;
        let put = damage(canvas.kept, &painted.rects);
        #[cfg(test)]
        if let Some(feedback) = &mut self.feedback {
            feedback.sample(canvas.kept && painted.rects.is_empty());
        }
        // Publish hit regions only after painting succeeds and just before
        // committing the corresponding pixels.
        self.regions.clear();
        self.regions.extend(
            window_hit_regions(rt)
                .iter()
                .filter_map(|&rect| visible_region(rect, core.at.size)),
        );
        let Some(Live {
            backing: Backing::Layer(layer),
            wayland_present,
            wayland_present_probed,
            ..
        }) = core.surface.live_mut()
        else {
            return Err("CPU overlay lost its Wayland layer surface".into());
        };
        layer.input_regions(&self.regions, core.interactive);
        let ids = rt.take_after_presented();
        let want_feedback =
            !ids.is_empty() || core.after_presented.has_pending_wayland_presentation();
        let seq = if want_feedback {
            if !*wayland_present_probed {
                *wayland_present_probed = true;
                let (display, window) = layer.raw_handles();
                *wayland_present = SurfacePresentation::from_raw_handles(display, window);
            }
            wayland_present
                .as_mut()
                .and_then(SurfacePresentation::request_feedback)
        } else {
            None
        };
        let frame = layer.request_frame();
        let wait = if want_feedback {
            wayland_layer_wait(seq, frame)
        } else {
            None
        };
        if layer.flush_staged() {
            layer.flush_checked();
        }
        if !self.frames.present(put) {
            core.record_overlay_presented(&mut **app, ids, None);
            core.note_overlay_committed(&mut **app, false, false);
            return Err("Wayland shared-memory commit failed".into());
        }
        layer.note_presented();
        if let Some(WaitKind::WaylandPresentation(seq)) = wait {
            core.after_presented.rearm_wayland_presentation(seq);
        }
        if let Some(frame) = frame {
            core.after_presented.rearm_wayland_frame(frame);
        }
        core.record_overlay_presented(&mut **app, ids, wait);
        core.note_overlay_committed(&mut **app, false, true);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::{damage, paint_threads, visible_region};

    #[test]
    fn wide_panels_at_normal_scale_do_not_wake_workers_but_hidpi_keeps_parallel_painting() {
        assert_eq!(paint_threads((644, 328)), 1);
        assert_eq!(paint_threads((840, 328)), 1);
        assert_eq!(paint_threads((1240, 328)), 1);
        assert!(paint_threads((1241, 328)) > 1);
        assert!(paint_threads((644, 329)) > 1);
        assert!(paint_threads((1288, 656)) > 1);
    }

    #[test]
    fn only_retained_buffers_can_present_partial_changes() {
        let changed = [[0, 0, 64, 32], [128, 32, 192, 64]];
        assert_eq!(
            damage(true, &changed).present_rects(),
            Some(changed.as_slice())
        );
        assert_eq!(damage(false, &changed).present_rects(), None);
        // Even identical pixels may carry a new presentation request.
        assert!(!damage(true, &[]).is_empty());
        assert_eq!(
            damage(true, &[]).present_rects(),
            Some([[0, 0, 1, 1]].as_slice())
        );
        assert_eq!(damage(false, &[]).present_rects(), None);
    }

    #[test]
    fn sliding_content_accepts_input_only_inside_the_layer() {
        let size = (644., 328.);
        assert_eq!(visible_region([f32::NAN, 0., 604., 36.], size), None);
        assert_eq!(visible_region([40., -33., 604., 0.], size), None);
        assert_eq!(
            visible_region([54., -6., 299., 10.], size),
            Some([54., 0., 299., 10.])
        );
        assert_eq!(
            visible_region([-5., 4., 650., 350.], size),
            Some([0., 4., 644., 328.])
        );
        assert_eq!(
            visible_region([40., 4., 604., 36.], size),
            Some([40., 4., 604., 36.])
        );
    }
}
