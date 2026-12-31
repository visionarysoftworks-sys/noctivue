use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};

const MAX_FRAME_SECONDS: f64 = 0.1;

/// Timing curve of an animation.
#[derive(Clone, Copy, Debug)]
enum Curve {
    /// Legacy easing codes `0..=3` plus CSS presets `4..=7`.
    Easing(i32),
    /// CSS-style `cubic-bezier(x1, y1, x2, y2)`.
    Bezier(f64, f64, f64, f64),
    /// Damped spring from `from` to `to`, initial velocity 0. Handles under-,
    /// critically- and over-damped systems in closed form.
    Spring { omega0: f64, zeta: f64 },
}

/// Evaluate a unit cubic-bezier timing function at time fraction `x`.
fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, x: f64) -> f64 {
    let sample = |a: f64, b: f64, t: f64| ((1.0 - 3.0 * b + 3.0 * a) * t + (3.0 * b - 6.0 * a)) * t * t + 3.0 * a * t;
    let slope = |a: f64, b: f64, t: f64| 3.0 * (1.0 - 3.0 * b + 3.0 * a) * t * t + 2.0 * (3.0 * b - 6.0 * a) * t + 3.0 * a;
    let x = x.clamp(0.0, 1.0);
    // Newton-Raphson, then bisection fallback for flat slopes.
    let mut t = x;
    for _ in 0..8 {
        let error = sample(x1, x2, t) - x;
        if error.abs() < 1e-7 {
            return sample(y1, y2, t);
        }
        let d = slope(x1, x2, t);
        if d.abs() < 1e-6 {
            break;
        }
        t -= error / d;
    }
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    t = x;
    for _ in 0..40 {
        let value = sample(x1, x2, t);
        if (value - x).abs() < 1e-7 {
            break;
        }
        if value < x {
            lo = t;
        } else {
            hi = t;
        }
        t = (lo + hi) / 2.0;
    }
    sample(y1, y2, t)
}

/// Spring displacement from the target at time `t` (initial offset `d0`).
fn spring_displacement(omega0: f64, zeta: f64, d0: f64, t: f64) -> f64 {
    if (zeta - 1.0).abs() < 1e-9 {
        (-omega0 * t).exp() * d0 * (1.0 + omega0 * t)
    } else if zeta < 1.0 {
        let wd = omega0 * (1.0 - zeta * zeta).sqrt();
        (-zeta * omega0 * t).exp() * d0 * ((wd * t).cos() + (zeta * omega0 / wd) * (wd * t).sin())
    } else {
        let root = (zeta * zeta - 1.0).sqrt();
        let (r1, r2) = (-omega0 * (zeta - root), -omega0 * (zeta + root));
        let (c1, c2) = (d0 * r2 / (r2 - r1), -d0 * r1 / (r2 - r1));
        c1 * (r1 * t).exp() + c2 * (r2 * t).exp()
    }
}

/// Decay rate of the spring's envelope, used to decide when it has settled.
fn spring_decay_rate(omega0: f64, zeta: f64) -> f64 {
    if zeta < 1.0 {
        zeta * omega0
    } else if (zeta - 1.0).abs() < 1e-9 {
        omega0
    } else {
        omega0 * (zeta - (zeta * zeta - 1.0).sqrt())
    }
}

#[derive(Clone, Debug)]
struct Animation {
    from: f64,
    to: f64,
    duration_seconds: f64,
    elapsed_seconds: f64,
    curve: Curve,
    value: f64,
    complete: bool,
}

impl Animation {
    fn new(from: f64, to: f64, duration_millis: i64, easing: i32, reduced_motion: bool) -> Self {
        Self::with_curve(from, to, duration_millis, Curve::Easing(easing), reduced_motion)
    }

    fn with_curve(from: f64, to: f64, duration_millis: i64, curve: Curve, reduced_motion: bool) -> Self {
        let is_spring = matches!(curve, Curve::Spring { .. });
        let duration_seconds = if reduced_motion {
            0.0
        } else {
            duration_millis as f64 / 1000.0
        };
        let complete = reduced_motion || (!is_spring && duration_seconds == 0.0) || from == to;
        Self {
            from,
            to,
            duration_seconds,
            elapsed_seconds: 0.0,
            curve,
            value: if complete { to } else { from },
            complete,
        }
    }

    fn tick(&mut self, seconds: f64) {
        if self.complete {
            return;
        }
        if let Curve::Spring { omega0, zeta } = self.curve {
            self.elapsed_seconds += seconds;
            let d0 = self.from - self.to;
            let t = self.elapsed_seconds;
            let threshold = 5e-4 * d0.abs().max(1.0);
            self.value = self.to + spring_displacement(omega0, zeta, d0, t);
            // Envelope bound (factor 4 covers the overdamped coefficients).
            let envelope = 4.0 * d0.abs() * (-spring_decay_rate(omega0, zeta) * t).exp();
            if envelope < threshold {
                self.value = self.to;
                self.complete = true;
            }
            return;
        }
        self.elapsed_seconds = (self.elapsed_seconds + seconds).min(self.duration_seconds);
        let progress = (self.elapsed_seconds / self.duration_seconds).clamp(0.0, 1.0);
        let eased = match self.curve {
            Curve::Bezier(x1, y1, x2, y2) => cubic_bezier(x1, y1, x2, y2, progress),
            Curve::Easing(code) => match code {
                0 => progress,
                1 => progress * progress,
                2 => 1.0 - (1.0 - progress).powi(2),
                3 if progress < 0.5 => 2.0 * progress * progress,
                3 => 1.0 - (-2.0 * progress + 2.0).powi(2) / 2.0,
                4 => cubic_bezier(0.25, 0.1, 0.25, 1.0, progress),
                5 => cubic_bezier(0.42, 0.0, 1.0, 1.0, progress),
                6 => cubic_bezier(0.0, 0.0, 0.58, 1.0, progress),
                7 => cubic_bezier(0.42, 0.0, 0.58, 1.0, progress),
                _ => progress,
            },
            Curve::Spring { .. } => progress,
        };
        self.value = self.from + (self.to - self.from) * eased;
        self.complete = progress >= 1.0;
        if self.complete {
            self.value = self.to;
        }
    }
}

static NEXT_ANIMATION_ID: AtomicI32 = AtomicI32::new(1);
static ANIMATIONS: OnceLock<Mutex<HashMap<i32, Animation>>> = OnceLock::new();

fn animations() -> &'static Mutex<HashMap<i32, Animation>> {
    ANIMATIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn has_active_animation(registry: &HashMap<i32, Animation>) -> bool {
    registry.values().any(|animation| !animation.complete)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_animation_create(
    from: f64,
    to: f64,
    duration_millis: i64,
    easing: i32,
    reduced_motion: i32,
) -> i32 {
    if !from.is_finite() || !to.is_finite() || duration_millis < 0 || !(0..=7).contains(&easing) {
        return -1;
    }
    let id = NEXT_ANIMATION_ID.fetch_add(1, Ordering::Relaxed);
    if id <= 0 {
        return -1;
    }
    let mut registry = match animations().lock() {
        Ok(registry) => registry,
        Err(_) => return -1,
    };
    registry.insert(
        id,
        Animation::new(from, to, duration_millis, easing, reduced_motion != 0),
    );
    id
}

fn register(animation: Animation) -> i32 {
    let id = NEXT_ANIMATION_ID.fetch_add(1, Ordering::Relaxed);
    if id <= 0 {
        return -1;
    }
    match animations().lock() {
        Ok(mut registry) => {
            registry.insert(id, animation);
            id
        }
        Err(_) => -1,
    }
}

/// Create an animation with a CSS-style `cubic-bezier(x1, y1, x2, y2)` curve.
/// `x1` and `x2` must lie in `[0, 1]`.
#[no_mangle]
pub extern "C" fn noctivue_gui_animation_create_bezier(
    from: f64,
    to: f64,
    duration_millis: i64,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    reduced_motion: i32,
) -> i32 {
    if ![from, to, x1, y1, x2, y2].iter().all(|v| v.is_finite())
        || duration_millis < 0
        || !(0.0..=1.0).contains(&x1)
        || !(0.0..=1.0).contains(&x2)
    {
        return -1;
    }
    register(Animation::with_curve(
        from,
        to,
        duration_millis,
        Curve::Bezier(x1, y1, x2, y2),
        reduced_motion != 0,
    ))
}

/// Create a damped-spring animation from `from` to `to` (initial velocity 0).
/// `damping_ratio` < 1 oscillates, 1 is critically damped, > 1 is overdamped.
/// `stiffness` is in 1/s^2 per unit mass; the animation completes when the
/// motion settles within 0.05% of the travel (at least 0.0005 units).
#[no_mangle]
pub extern "C" fn noctivue_gui_animation_create_spring(
    from: f64,
    to: f64,
    stiffness: f64,
    damping_ratio: f64,
    reduced_motion: i32,
) -> i32 {
    if ![from, to, stiffness, damping_ratio].iter().all(|v| v.is_finite())
        || stiffness <= 0.0
        || damping_ratio <= 0.0
    {
        return -1;
    }
    register(Animation::with_curve(
        from,
        to,
        0,
        Curve::Spring {
            omega0: stiffness.sqrt(),
            zeta: damping_ratio,
        },
        reduced_motion != 0,
    ))
}

#[no_mangle]
pub extern "C" fn noctivue_gui_animation_tick_all(seconds: f64) -> i32 {
    if !seconds.is_finite() || seconds <= 0.0 {
        return -1;
    }
    let seconds = seconds.min(MAX_FRAME_SECONDS);
    let mut registry = match animations().lock() {
        Ok(registry) => registry,
        Err(_) => return -1,
    };
    for animation in registry.values_mut() {
        animation.tick(seconds);
    }
    0
}

#[no_mangle]
pub extern "C" fn noctivue_gui_animation_has_active() -> i32 {
    match animations().lock() {
        Ok(registry) => i32::from(has_active_animation(&registry)),
        Err(_) => -1,
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_animation_value(id: i32) -> f64 {
    match animations().lock() {
        Ok(registry) => registry
            .get(&id)
            .map_or(f64::NAN, |animation| animation.value),
        Err(_) => f64::NAN,
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_animation_is_complete(id: i32) -> i32 {
    match animations().lock() {
        Ok(registry) => registry
            .get(&id)
            .map_or(-1, |animation| i32::from(animation.complete)),
        Err(_) => -1,
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_animation_is_valid(id: i32) -> i32 {
    match animations().lock() {
        Ok(registry) => i32::from(registry.contains_key(&id)),
        Err(_) => 0,
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_animation_destroy(id: i32) -> i32 {
    let mut registry = match animations().lock() {
        Ok(registry) => registry,
        Err(_) => return -1,
    };
    if registry.remove(&id).is_some() {
        0
    } else {
        -1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static FFI_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn scheduler_reports_only_incomplete_animations_as_active() {
        let mut registry = HashMap::new();
        registry.insert(1, Animation::new(0.0, 1.0, 100, 0, false));
        assert!(has_active_animation(&registry));
        registry.get_mut(&1).unwrap().tick(0.1);
        assert!(!has_active_animation(&registry));
    }

    #[test]
    fn scheduler_interpolates_and_finishes_at_target() {
        let mut animation = Animation::new(10.0, 20.0, 1000, 0, false);
        animation.tick(0.25);
        assert_eq!(animation.value, 12.5);
        assert!(!animation.complete);
        animation.tick(0.75);
        assert_eq!(animation.value, 20.0);
        assert!(animation.complete);
    }

    #[test]
    fn easing_changes_intermediate_progress() {
        let mut ease_in = Animation::new(0.0, 100.0, 1000, 1, false);
        let mut ease_out = Animation::new(0.0, 100.0, 1000, 2, false);
        ease_in.tick(0.5);
        ease_out.tick(0.5);
        assert_eq!(ease_in.value, 25.0);
        assert_eq!(ease_out.value, 75.0);
    }

    #[test]
    fn reduced_motion_completes_immediately() {
        let animation = Animation::new(2.0, 8.0, 900, 3, true);
        assert_eq!(animation.value, 8.0);
        assert!(animation.complete);
    }

    #[test]
    fn ffi_validates_and_releases_animation_handles() {
        let _guard = FFI_TEST_LOCK.lock().expect("animation FFI test lock");
        let id = noctivue_gui_animation_create(1.0, 5.0, 100, 0, 0);
        assert!(id > 0);
        assert_eq!(noctivue_gui_animation_is_valid(id), 1);
        assert_eq!(noctivue_gui_animation_is_complete(id), 0);
        assert_eq!(noctivue_gui_animation_tick_all(0.1), 0);
        assert_eq!(noctivue_gui_animation_value(id), 5.0);
        assert_eq!(noctivue_gui_animation_is_complete(id), 1);
        assert_eq!(noctivue_gui_animation_tick_all(f64::NAN), -1);
        assert_eq!(noctivue_gui_animation_destroy(id), 0);
        assert_eq!(noctivue_gui_animation_is_valid(id), 0);
        assert!(noctivue_gui_animation_value(id).is_nan());
    }

    #[test]
    fn css_presets_match_reference_values() {
        // Reference points of CSS `ease` (0.25,0.1,0.25,1) and `ease-in-out`.
        assert!((cubic_bezier(0.25, 0.1, 0.25, 1.0, 0.5) - 0.8024).abs() < 1e-3);
        assert!((cubic_bezier(0.42, 0.0, 0.58, 1.0, 0.5) - 0.5).abs() < 1e-6);
        assert_eq!(cubic_bezier(0.42, 0.0, 1.0, 1.0, 0.0), 0.0);
        assert!((cubic_bezier(0.42, 0.0, 1.0, 1.0, 1.0) - 1.0).abs() < 1e-9);
        // Linear bezier is identity.
        assert!((cubic_bezier(0.0, 0.0, 1.0, 1.0, 0.37) - 0.37).abs() < 1e-6);
    }

    #[test]
    fn bezier_animation_is_monotonic_and_ends_on_target() {
        let _guard = FFI_TEST_LOCK.lock().expect("animation FFI test lock");
        let id = noctivue_gui_animation_create_bezier(0.0, 100.0, 1000, 0.42, 0.0, 0.58, 1.0, 0);
        assert!(id > 0);
        let mut last = -1.0;
        for _ in 0..20 {
            noctivue_gui_animation_tick_all(0.05);
            let value = noctivue_gui_animation_value(id);
            assert!(value >= last);
            last = value;
        }
        assert_eq!(noctivue_gui_animation_is_complete(id), 1);
        assert_eq!(last, 100.0);
        noctivue_gui_animation_destroy(id);
        assert_eq!(noctivue_gui_animation_create_bezier(0.0, 1.0, 100, 1.5, 0.0, 0.5, 1.0, 0), -1);
    }

    fn run_spring(zeta: f64) -> (f64, f64, f64) {
        let mut animation = Animation::with_curve(0.0, 100.0, 0, Curve::Spring { omega0: 20.0, zeta }, false);
        let (mut peak, mut min_after, mut t) = (0.0_f64, f64::MAX, 0.0);
        while !animation.complete && t < 20.0 {
            animation.tick(0.01);
            t += 0.01;
            peak = peak.max(animation.value);
            min_after = min_after.min(animation.value);
        }
        assert!(animation.complete, "spring zeta={zeta} must settle");
        assert_eq!(animation.value, 100.0);
        (peak, min_after, t)
    }

    #[test]
    fn spring_damping_regimes_behave() {
        let (under_peak, _, _) = run_spring(0.3);
        assert!(under_peak > 105.0, "under-damped overshoots, peak {under_peak}");
        let (crit_peak, _, _) = run_spring(1.0);
        assert!(crit_peak <= 100.0001, "critically damped does not overshoot");
        let (over_peak, _, over_t) = run_spring(3.0);
        let (_, _, crit_t) = run_spring(1.0);
        assert!(over_peak <= 100.0001, "over-damped does not overshoot");
        assert!(over_t > crit_t, "over-damped settles slower than critical");
    }

    #[test]
    fn spring_starts_at_origin_and_validates_input() {
        let _guard = FFI_TEST_LOCK.lock().expect("animation FFI test lock");
        let id = noctivue_gui_animation_create_spring(10.0, 50.0, 400.0, 0.5, 0);
        assert!(id > 0);
        assert_eq!(noctivue_gui_animation_value(id), 10.0);
        assert_eq!(noctivue_gui_animation_is_complete(id), 0);
        noctivue_gui_animation_destroy(id);
        assert_eq!(noctivue_gui_animation_create_spring(0.0, 1.0, 0.0, 1.0, 0), -1);
        assert_eq!(noctivue_gui_animation_create_spring(0.0, 1.0, 100.0, f64::NAN, 0), -1);
        let reduced = noctivue_gui_animation_create_spring(0.0, 9.0, 100.0, 0.5, 1);
        assert_eq!(noctivue_gui_animation_value(reduced), 9.0);
        assert_eq!(noctivue_gui_animation_is_complete(reduced), 1);
        noctivue_gui_animation_destroy(reduced);
    }

    #[test]
    fn preset_easing_codes_accepted_and_unknown_rejected() {
        let _guard = FFI_TEST_LOCK.lock().expect("animation FFI test lock");
        for code in 0..=7 {
            let id = noctivue_gui_animation_create(0.0, 1.0, 100, code, 0);
            assert!(id > 0, "code {code}");
            noctivue_gui_animation_destroy(id);
        }
        assert_eq!(noctivue_gui_animation_create(0.0, 1.0, 100, 8, 0), -1);
    }
}
