use super::*;
use rune::{Curve, Easing, Spring};

pub(super) fn accent(s: &OverlayState) -> Color {
    Color::srgb(match s.scene {
        Scene::Touch if s.touch.shows_check() => 0x0a84ff,
        Scene::Acknowledged => 0x0a84ff,
        Scene::Touch if s.touch == Touch::Unknown => 0xff9f0a,
        Scene::Touch => 0x64d2ff,
        Scene::Information | Scene::Secret | Scene::Confirm | Scene::Agent => 0xbf5af2,
        Scene::Countdown | Scene::Unknown => 0xff9f0a,
        Scene::Running => 0x409cff,
        Scene::Success => 0x32d74b,
        Scene::Error => 0xff5263,
    })
}

pub(super) fn control(button: El, animate: bool) -> El {
    let button = button
        .hit()
        .radius(10.)
        .hover_fill(Color::WHITE.alpha(0.09))
        .press_fill(Color::WHITE.alpha(0.17));
    if !animate {
        return button.hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT);
    }
    button
        .press_scale(0.91)
        .press_motion(Spring::new(0.1, 0.), Spring::new(0.24, 0.18))
        .hover_motion(
            Curve::tween(0.16, Easing::ENTER),
            Curve::tween(0.16, Easing::EASE_OUT),
        )
}

pub(super) const ENTER: f64 = 0.34;
pub(super) const EXIT: f64 = 0.22;
pub(super) const PANEL_SPRING: Spring = Spring::new(0.42, 0.12);

pub(super) fn auto_exit(s: &OverlayState) -> Option<f64> {
    s.auto_close_after()
        .map(|end| if s.theme.animation { end - EXIT } else { end })
}

fn entry(time: f64) -> f32 {
    1. - (1. - (time / ENTER).clamp(0., 1.) as f32).powi(3)
}

pub(super) fn reveal(s: &OverlayState) -> f32 {
    if !s.theme.animation {
        return 1.;
    }
    // Hyprland hit-tests the stationary pointer at map time, before the first tick.
    let instant_entry = s.hyprland_secret && s.scene == Scene::Secret;
    let start = s.exit_started.unwrap_or(s.last_tick);
    let mut elapsed = s.last_tick - start;
    if let Some(exit) = auto_exit(s) {
        elapsed = elapsed.max(s.elapsed_seconds - exit);
    }
    let t = (elapsed / EXIT).clamp(0., 1.) as f32;
    let visible = if instant_entry { 1. } else { entry(start) };
    visible * (1. - t.powi(3))
}

pub(super) fn panel(card: El, s: &OverlayState, height: f32) -> El {
    let spring = if s.collapsed {
        Spring::new(0.30, 0.03)
    } else {
        PANEL_SPRING
    };
    let p = reveal(s);
    card.key("capsule")
        .animated_changes()
        .motion(spring)
        .origin(0.5, 0.)
        .offset(0., (p - 1.) * height)
        .offset_motion(rune::Anim::INSTANT)
        .opacity(p)
        .opacity_motion(rune::Anim::INSTANT)
}

const BRASS: u32 = 0xd4af57;

fn unlock_frame(elapsed: f64, animate: bool) -> usize {
    if !animate {
        return OPEN;
    }
    // Let the success icon settle into the header before releasing the shackle.
    (((elapsed - 0.12) / 0.48).clamp(0., 1.) * OPEN as f64).round() as usize
}

const OPEN: usize = 48;

fn unlock(frame: usize) -> El {
    use std::sync::OnceLock;
    static FRAMES: [OnceLock<rune::OwnedIcon>; OPEN + 1] = [const { OnceLock::new() }; OPEN + 1];
    let icon = FRAMES[frame].get_or_init(|| {
        let t = frame as f32 / OPEN as f32;
        // Lift the free end first, then swing it around the right post.
        let lift = 1. - (1. - (t / 0.32).min(1.)).powi(3);
        let swing = ((t - 0.24) / 0.76).clamp(0., 1.);
        let turn = 0.5 - 0.5 * (std::f32::consts::PI * swing).cos();
        let x = -3. * turn;
        let y = 2. * lift;
        let width = -10. + 19. * turn;
        let top = 2. - 0.8 * lift;
        let end = 10. - 1.8 * lift;
        let mid = width * 0.5;
        let path = format!(r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" transform="translate({x} 0)">
            <path transform="translate(0 {y})" d="M6 10H18Q20 10 20 12V19Q20 21 18 21H6Q4 21 4 19V12Q4 10 6 10M12 14V17"/>
            <path transform="translate(17 0)" d="M0 {}V6 C0 {top} {mid} {top} {mid} {top} S{width} {top} {width} 6 V{end}"/>
            </g>"#, 10.+y);
        rune::OwnedIcon::from_parts("unlock",24.,path)
    });
    rune::icon(icon, 24.)
        .key("unlock")
        .color(Color::srgb(BRASS))
}

// Cache the stroke geometry at 100 Hz. The host clock sets the playback speed.
const SETTLED: usize = 84;

pub(super) fn icon_animating(s: &OverlayState) -> bool {
    s.theme.animation
        && s.scene == Scene::Success
        && if s.unlock_on_success {
            unlock_frame(s.elapsed_seconds, true) < OPEN
        } else {
            success_frame(s.elapsed_seconds, true) < SETTLED
        }
}

fn success_frame(elapsed: f64, animate: bool) -> usize {
    if !animate {
        return SETTLED;
    }
    ((elapsed * 100.).round() as usize).min(SETTLED)
}

fn success_pose(seconds: f32) -> (f32, f32, f32) {
    let ease = |start: f32, end: f32| {
        let t = ((seconds - start) / (end - start)).clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    let ring = ease(0.09, 0.42);
    let check = ease(0.42, 0.63);
    let scale = 1.
        + 0.05 * (ease(0.57, 0.68) - ease(0.48, 0.57))
        + 0.08 * (ease(0.57, 0.68) - ease(0.68, 0.84));
    (ring, check, scale)
}

fn success(frame: usize, color: Color) -> El {
    use std::sync::OnceLock;
    static FRAMES: [OnceLock<rune::OwnedIcon>; SETTLED + 1] =
        [const { OnceLock::new() }; SETTLED + 1];
    let icon = FRAMES[frame].get_or_init(|| {
        let (ring, check, scale) = success_pose(frame as f32 / 100.);
        let circle = if ring == 1. {
            "M12 2A10 10 0 1 1 12 22A10 10 0 1 1 12 2".to_owned()
        } else {
            let (sin, cos) = (ring * std::f32::consts::TAU).sin_cos();
            format!("M12 2A10 10 0 {} 1 {} {}", u8::from(ring > 0.5), 12.+10.*sin, 12.-10.*cos)
        };
        // Split the stroke by segment length so it keeps moving through the corner.
        let mark = if check == 0. {
            String::new()
        } else if check < 0.38 {
            let d = 4. * check / 0.38;
            format!("M7 12l{d} {d}")
        } else {
            let t = (check - 0.38) / 0.62;
            format!("M7 12L11 16l{} {}", 6.*t, -7.*t)
        };
        let svg = format!(r#"<path transform="translate(12 12) scale({scale}) translate(-12 -12)" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" d="{circle}{mark}"/>"#);
        rune::OwnedIcon::from_parts("success", 24., svg)
    });
    rune::icon(icon, 24.).key("SUCCESS").color(color)
}

pub(super) fn status_icon(s: &OverlayState, color: Color, animate: bool) -> El {
    let (icon, color) = match s.scene {
        Scene::Acknowledged => return rune::icon(&CHECK, 24.).key("check").color(color),
        Scene::Success if s.unlock_on_success => {
            return unlock(unlock_frame(s.elapsed_seconds, animate));
        }
        Scene::Success => return success(success_frame(s.elapsed_seconds, animate), color),
        Scene::Error => (&ERROR, color),
        Scene::Unknown => (&UNKNOWN, color),
        Scene::Countdown | Scene::Running => (&CLOCK, color),
        Scene::Information | Scene::Secret | Scene::Confirm | Scene::Agent => {
            (&LOCK, Color::srgb(BRASS))
        }
        Scene::Touch => (&FINGERPRINT, color),
    };
    if s.scene != Scene::Touch {
        return rune::icon(icon, 24.).key(icon.name).color(color);
    }
    let t = if animate {
        s.touch_progress
    } else {
        f32::from(s.touch.shows_check())
    };
    let fade = t * t * (3. - 2. * t);
    let mut fingerprint = rune::icon(icon, 24.)
        .key("fingerprint")
        .color(color)
        .opacity(1. - fade)
        .scale(1. - 0.18 * fade);
    if animate && s.touch == Touch::Waiting {
        fingerprint = fingerprint.looping(rune::LoopSpec::opacity(2.4, 0., 0.64, 1.));
    }
    el().size(24., 24.)
        .child(fingerprint.pin(Some(0.), Some(0.), None, None))
        .child(
            rune::icon(&CHECK, 24.)
                .key("check")
                .color(color)
                .opacity(fade)
                .scale(0.65 + 0.35 * fade + 0.22 * (std::f32::consts::PI * t).sin())
                .pin(Some(0.), Some(0.), None, None),
        )
}

macro_rules! symbol {
    ($name:ident, $path:literal) => {
        static $name: rune::Icon = rune::Icon {
            name: stringify!($name),
            view: 24.,
            body: concat!(r#"<path fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" d=""#, $path, r#""/>"#),
        };
    };
}
symbol!(
    LOCK,
    "M6 10H18Q20 10 20 12V19Q20 21 18 21H6Q4 21 4 19V12Q4 10 6 10M7 10V7A5 5 0 0 1 17 7V10M12 14V17"
);
symbol!(
    CLOCK,
    "M12 2A10 10 0 1 0 12 22A10 10 0 1 0 12 2M12 6V12L16 14"
);
pub(super) fn elapsed_icon(side: f32) -> El {
    rune::icon(&CLOCK, side).key("provider-clock")
}
pub(super) fn sudo_auth_icon() -> El {
    rune::icon(&LOCK, 14.).key("sudo-auth-icon")
}
symbol!(
    ERROR,
    "M12 2A10 10 0 1 0 12 22A10 10 0 1 0 12 2M8.5 8.5L15.5 15.5M8.5 15.5L15.5 8.5"
);
symbol!(UNKNOWN, "M12 3L22 21H2ZM12 9V13M12 17V17.2");
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn success_draws_ring_then_check_and_settles_before_exit() {
        let (ring, check, _) = success_pose(0.25);
        assert!(ring > 0. && ring < 1.);
        assert_eq!(check, 0.);
        let (ring, check, _) = success_pose(0.5);
        assert_eq!(ring, 1.);
        assert!(check > 0. && check < 1.);
        assert!(success_pose(0.68).2 > 1.);
        assert_eq!(success_pose(1.), (1., 1., 1.));
        assert_eq!(success_frame(0., false), success_frame(1., true));
    }

    #[test]
    fn unlock_settles_before_exit_and_skips_motion_when_disabled() {
        assert_eq!(unlock_frame(0., true), 0);
        assert!((1..OPEN).contains(&unlock_frame(0.36, true)));
        assert_eq!(unlock_frame(0.6, true), OPEN);
        assert_eq!(unlock_frame(0., false), OPEN);
    }
}
