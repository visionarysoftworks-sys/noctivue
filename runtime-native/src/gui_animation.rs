use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};

const MAX_FRAME_SECONDS: f64 = 0.1;

#[derive(Clone, Debug)]
struct Animation {
    from: f64,
    to: f64,
    duration_seconds: f64,
    elapsed_seconds: f64,
    easing: i32,
    value: f64,
    complete: bool,
}

impl Animation {
    fn new(from: f64, to: f64, duration_millis: i64, easing: i32, reduced_motion: bool) -> Self {
        let duration_seconds = if reduced_motion {
            0.0
        } else {
            duration_millis as f64 / 1000.0
        };
        let complete = duration_seconds == 0.0;
        Self {
            from,
            to,
            duration_seconds,
            elapsed_seconds: 0.0,
            easing,
            value: if complete { to } else { from },
            complete,
        }
    }

    fn tick(&mut self, seconds: f64) {
        if self.complete {
            return;
        }
        self.elapsed_seconds = (self.elapsed_seconds + seconds).min(self.duration_seconds);
        let progress = (self.elapsed_seconds / self.duration_seconds).clamp(0.0, 1.0);
        let eased = match self.easing {
            0 => progress,
            1 => progress * progress,
            2 => 1.0 - (1.0 - progress).powi(2),
            3 if progress < 0.5 => 2.0 * progress * progress,
            3 => 1.0 - (-2.0 * progress + 2.0).powi(2) / 2.0,
            _ => progress,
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

#[no_mangle]
pub extern "C" fn noctivue_gui_animation_create(
    from: f64,
    to: f64,
    duration_millis: i64,
    easing: i32,
    reduced_motion: i32,
) -> i32 {
    if !from.is_finite() || !to.is_finite() || duration_millis < 0 || !(0..=3).contains(&easing) {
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
}
