use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};

const MAX_FRAME_SECONDS: f64 = 0.1;
const MAX_OVERSCROLL: f64 = 72.0;
const VELOCITY_TIME_CONSTANT: f64 = 0.08;
const SPRING_STIFFNESS: f64 = 180.0;
const SPRING_DAMPING: f64 = 24.0;
const FRICTION: f64 = 4.2;

/// Physics parameters of one platform's scroll feel.
///
/// The numbers are tunable approximations of each platform's documented
/// behaviour (decelerating fling, edge treatment); they were not measured on
/// devices. `DEFAULT` reproduces the engine's original constants exactly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollProfile {
    pub friction: f64,
    pub spring_stiffness: f64,
    pub spring_damping: f64,
    /// Maximum overscroll distance; `0` disables overscroll (hard clamp).
    pub max_overscroll: f64,
    pub velocity_time_constant: f64,
    pub rubber_band: bool,
    /// Drop the minor axis of a 2D drag when one axis dominates (touch).
    pub axis_lock: bool,
}

impl ScrollProfile {
    pub const DEFAULT: Self = Self {
        friction: FRICTION,
        spring_stiffness: SPRING_STIFFNESS,
        spring_damping: SPRING_DAMPING,
        max_overscroll: MAX_OVERSCROLL,
        velocity_time_constant: VELOCITY_TIME_CONSTANT,
        rubber_band: false,
        axis_lock: false,
    };
    /// iOS / macOS: long glide, resisted rubber-band edge, critically damped return.
    pub const APPLE: Self = Self {
        friction: 2.0,
        spring_stiffness: 220.0,
        spring_damping: 2.0 * 14.832, // critical for k = 220
        max_overscroll: 120.0,
        velocity_time_constant: 0.06,
        rubber_band: true,
        axis_lock: true,
    };
    /// Android: shorter glide, hard edge (edge glow / stretch is drawn by the UI).
    pub const ANDROID: Self = Self {
        friction: 3.4,
        spring_stiffness: 180.0,
        spring_damping: 24.0,
        max_overscroll: 0.0,
        velocity_time_constant: 0.08,
        rubber_band: false,
        axis_lock: true,
    };
    /// Windows: quick settle, small edge give.
    pub const WINDOWS: Self = Self {
        friction: 5.5,
        spring_stiffness: 260.0,
        spring_damping: 32.0,
        max_overscroll: 24.0,
        velocity_time_constant: 0.07,
        rubber_band: false,
        axis_lock: false,
    };
    /// Linux desktop (GTK-like kinetic scrolling): hard edge.
    pub const LINUX: Self = Self {
        friction: 4.0,
        spring_stiffness: 180.0,
        spring_damping: 24.0,
        max_overscroll: 0.0,
        velocity_time_constant: 0.08,
        rubber_band: false,
        axis_lock: false,
    };

    /// `0` default, `1` apple, `2` android, `3` windows, `4` linux.
    pub fn from_code(code: i32) -> Option<Self> {
        Some(match code {
            0 => Self::DEFAULT,
            1 => Self::APPLE,
            2 => Self::ANDROID,
            3 => Self::WINDOWS,
            4 => Self::LINUX,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug)]
struct ScrollState {
    parent: i32,
    content_extent: f64,
    viewport_extent: f64,
    offset: f64,
    velocity: f64,
    profile: ScrollProfile,
}

impl ScrollState {
    fn new(parent: i32, content_extent: f64, viewport_extent: f64) -> Self {
        Self {
            parent,
            content_extent,
            viewport_extent,
            offset: 0.0,
            velocity: 0.0,
            profile: ScrollProfile::DEFAULT,
        }
    }

    fn max_offset(&self) -> f64 {
        (self.content_extent - self.viewport_extent).max(0.0)
    }

    fn set_metrics(&mut self, content_extent: f64, viewport_extent: f64) {
        self.content_extent = content_extent;
        self.viewport_extent = viewport_extent;
        self.offset = self.offset.clamp(0.0, self.max_offset());
    }

    fn apply_input(&mut self, delta: f64, seconds: f64) -> f64 {
        let max_offset = self.max_offset();
        // Already overscrolled: input pushing further out is left over for
        // `absorb_overscroll` (so a drag keeps stretching instead of being
        // snapped back to the edge); input pulling back in is consumed first.
        let (below, above) = (self.offset < 0.0, self.offset > max_offset);
        if below || above {
            let outward = (below && delta < 0.0) || (above && delta > 0.0);
            if outward {
                return delta;
            }
            let bound = if below { 0.0 } else { max_offset };
            let needed = bound - self.offset; // signed distance back to the edge
            if delta.abs() < needed.abs() {
                self.offset += delta;
                self.velocity = delta / seconds;
                return 0.0;
            }
            self.offset = bound;
            let rest = delta - needed;
            return if rest.abs() > f64::EPSILON {
                self.apply_input(rest, seconds)
            } else {
                0.0
            };
        }
        let current = self.offset.clamp(0.0, max_offset);
        let next = (current + delta).clamp(0.0, max_offset);
        let consumed = next - current;
        self.offset = next;
        if consumed.abs() > f64::EPSILON {
            let sample_velocity = consumed / seconds;
            let alpha = 1.0 - (-seconds / self.profile.velocity_time_constant).exp();
            self.velocity += alpha * (sample_velocity - self.velocity);
        } else {
            self.velocity = 0.0;
        }
        delta - consumed
    }

    fn absorb_overscroll(&mut self, delta: f64, seconds: f64) {
        let max_offset = self.max_offset();
        let limit = self.profile.max_overscroll;
        if limit <= 0.0 {
            // Platforms without overscroll (Android < 12, GTK): clamp.
            self.offset = self.offset.clamp(0.0, max_offset);
            self.velocity = 0.0;
            return;
        }
        let bound = if self.offset > max_offset {
            max_offset
        } else {
            0.0
        };
        let stretch = self.offset - bound;
        let mut next = self.offset + delta;
        if self.profile.rubber_band {
            // Resistance grows with stretch: the farther past the edge, the
            // less a unit of input moves the content (iOS-style).
            let resistance = 1.0 / (1.0 + stretch.abs() / limit * 3.0);
            next = self.offset + delta * resistance;
        }
        self.offset = next.clamp(-limit, max_offset + limit);
        self.velocity = delta / seconds;
    }

    /// Start momentum at `velocity` (units/s), replacing the drag-smoothed
    /// estimate with a more accurate one (e.g. from a gesture recognizer).
    fn fling(&mut self, velocity: f64) {
        self.velocity = velocity.clamp(-MAX_FLING_VELOCITY, MAX_FLING_VELOCITY);
    }

    fn tick(&mut self, seconds: f64) {
        let max_offset = self.max_offset();
        if self.offset < 0.0 || self.offset > max_offset {
            let bound = if self.offset < 0.0 { 0.0 } else { max_offset };
            let acceleration = -self.profile.spring_stiffness * (self.offset - bound)
                - self.profile.spring_damping * self.velocity;
            self.velocity += acceleration * seconds;
            self.offset += self.velocity * seconds;
            self.offset = self.offset.clamp(
                -self.profile.max_overscroll,
                max_offset + self.profile.max_overscroll,
            );
            if (self.offset - bound).abs() < 0.1 && self.velocity.abs() < 1.0 {
                self.offset = bound;
                self.velocity = 0.0;
            }
        } else {
            self.offset += self.velocity * seconds;
            self.velocity *= (-self.profile.friction * seconds).exp();
            self.offset = self.offset.clamp(0.0, max_offset);
            if self.offset <= 0.0 || self.offset >= max_offset || self.velocity.abs() < 0.5 {
                self.velocity = 0.0;
            }
        }
    }
}

/// Hard cap on a fling so a corrupt input cannot launch content into orbit.
const MAX_FLING_VELOCITY: f64 = 20_000.0;

static NEXT_SCROLL_ID: AtomicI32 = AtomicI32::new(1);
static SCROLLS: OnceLock<Mutex<HashMap<i32, ScrollState>>> = OnceLock::new();

fn scrolls() -> &'static Mutex<HashMap<i32, ScrollState>> {
    SCROLLS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn valid_extent(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

fn valid_time(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

#[no_mangle]
pub extern "C" fn noctivue_gui_scroll_create(
    parent_id: i32,
    content_extent: f64,
    viewport_extent: f64,
) -> i32 {
    if parent_id < 0 || !valid_extent(content_extent) || !valid_extent(viewport_extent) {
        return -1;
    }
    let id = NEXT_SCROLL_ID.fetch_add(1, Ordering::Relaxed);
    if id <= 0 {
        return -1;
    }
    let mut registry = match scrolls().lock() {
        Ok(registry) => registry,
        Err(_) => return -1,
    };
    if parent_id != 0 && !registry.contains_key(&parent_id) {
        return -1;
    }
    registry.insert(
        id,
        ScrollState::new(parent_id, content_extent, viewport_extent),
    );
    id
}

#[no_mangle]
pub extern "C" fn noctivue_gui_scroll_destroy(id: i32) -> i32 {
    let mut registry = match scrolls().lock() {
        Ok(registry) => registry,
        Err(_) => return -1,
    };
    if registry.remove(&id).is_none() {
        return -1;
    }
    for state in registry.values_mut() {
        if state.parent == id {
            state.parent = 0;
        }
    }
    0
}

#[no_mangle]
pub extern "C" fn noctivue_gui_scroll_set_metrics(
    id: i32,
    content_extent: f64,
    viewport_extent: f64,
) -> i32 {
    if !valid_extent(content_extent) || !valid_extent(viewport_extent) {
        return -1;
    }
    let mut registry = match scrolls().lock() {
        Ok(registry) => registry,
        Err(_) => return -1,
    };
    let Some(state) = registry.get_mut(&id) else {
        return -1;
    };
    state.set_metrics(content_extent, viewport_extent);
    0
}

#[no_mangle]
pub extern "C" fn noctivue_gui_scroll_by(id: i32, delta: f64, seconds: f64) -> i32 {
    if !delta.is_finite() || !valid_time(seconds) {
        return -1;
    }
    let seconds = seconds.min(MAX_FRAME_SECONDS);
    let mut registry = match scrolls().lock() {
        Ok(registry) => registry,
        Err(_) => return -1,
    };
    if !registry.contains_key(&id) {
        return -1;
    }
    let mut current_id = id;
    let mut remaining = delta;
    let mut visited = Vec::new();
    loop {
        if visited.contains(&current_id) {
            return -1;
        }
        visited.push(current_id);
        let Some(state) = registry.get_mut(&current_id) else {
            return -1;
        };
        remaining = state.apply_input(remaining, seconds);
        let parent = state.parent;
        if remaining.abs() <= f64::EPSILON {
            return 0;
        }
        if parent == 0 {
            state.absorb_overscroll(remaining, seconds);
            return 0;
        }
        current_id = parent;
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_scroll_tick(id: i32, seconds: f64) -> i32 {
    if !valid_time(seconds) {
        return -1;
    }
    let seconds = seconds.min(MAX_FRAME_SECONDS);
    let mut registry = match scrolls().lock() {
        Ok(registry) => registry,
        Err(_) => return -1,
    };
    let Some(state) = registry.get_mut(&id) else {
        return -1;
    };
    state.tick(seconds);
    0
}

#[no_mangle]
pub extern "C" fn noctivue_gui_scroll_offset(id: i32) -> f64 {
    match scrolls().lock() {
        Ok(registry) => registry.get(&id).map_or(f64::NAN, |state| state.offset),
        Err(_) => f64::NAN,
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_scroll_velocity(id: i32) -> f64 {
    match scrolls().lock() {
        Ok(registry) => registry.get(&id).map_or(f64::NAN, |state| state.velocity),
        Err(_) => f64::NAN,
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_scroll_is_valid(id: i32) -> i32 {
    match scrolls().lock() {
        Ok(registry) => i32::from(registry.contains_key(&id)),
        Err(_) => 0,
    }
}

/// Select a platform scroll feel for a 1-D scroller (see `ScrollProfile::from_code`).
#[no_mangle]
pub extern "C" fn noctivue_gui_scroll_set_profile(id: i32, profile: i32) -> i32 {
    let Some(profile) = ScrollProfile::from_code(profile) else {
        return -1;
    };
    match scrolls().lock() {
        Ok(mut registry) => match registry.get_mut(&id) {
            Some(state) => {
                state.profile = profile;
                0
            }
            None => -1,
        },
        Err(_) => -1,
    }
}

// ---------------------------------------------------------------------------
// 2-D scrolling: two independent axes with per-axis chaining to a parent.
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Scroll2D {
    parent: i32,
    x: ScrollState,
    y: ScrollState,
}

static NEXT_SCROLL2D_ID: AtomicI32 = AtomicI32::new(1);
static SCROLLS2D: OnceLock<Mutex<HashMap<i32, Scroll2D>>> = OnceLock::new();

fn scrolls2d() -> &'static Mutex<HashMap<i32, Scroll2D>> {
    SCROLLS2D.get_or_init(|| Mutex::new(HashMap::new()))
}

#[no_mangle]
pub extern "C" fn noctivue_gui_scroll2d_create(
    parent_id: i32,
    content_width: f64,
    content_height: f64,
    viewport_width: f64,
    viewport_height: f64,
) -> i32 {
    if parent_id < 0
        || ![
            content_width,
            content_height,
            viewport_width,
            viewport_height,
        ]
        .iter()
        .all(|v| valid_extent(*v))
    {
        return -1;
    }
    let id = NEXT_SCROLL2D_ID.fetch_add(1, Ordering::Relaxed);
    if id <= 0 {
        return -1;
    }
    let Ok(mut registry) = scrolls2d().lock() else {
        return -1;
    };
    if parent_id != 0 && !registry.contains_key(&parent_id) {
        return -1;
    }
    registry.insert(
        id,
        Scroll2D {
            parent: parent_id,
            x: ScrollState::new(0, content_width, viewport_width),
            y: ScrollState::new(0, content_height, viewport_height),
        },
    );
    id
}

#[no_mangle]
pub extern "C" fn noctivue_gui_scroll2d_destroy(id: i32) -> i32 {
    match scrolls2d().lock() {
        Ok(mut registry) => {
            if registry.remove(&id).is_some() {
                for state in registry.values_mut() {
                    if state.parent == id {
                        state.parent = 0;
                    }
                }
                0
            } else {
                -1
            }
        }
        Err(_) => -1,
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_scroll2d_set_metrics(
    id: i32,
    content_width: f64,
    content_height: f64,
    viewport_width: f64,
    viewport_height: f64,
) -> i32 {
    if ![
        content_width,
        content_height,
        viewport_width,
        viewport_height,
    ]
    .iter()
    .all(|v| valid_extent(*v))
    {
        return -1;
    }
    match scrolls2d().lock() {
        Ok(mut registry) => match registry.get_mut(&id) {
            Some(state) => {
                state.x.set_metrics(content_width, viewport_width);
                state.y.set_metrics(content_height, viewport_height);
                0
            }
            None => -1,
        },
        Err(_) => -1,
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_scroll2d_set_profile(id: i32, profile: i32) -> i32 {
    let Some(profile) = ScrollProfile::from_code(profile) else {
        return -1;
    };
    match scrolls2d().lock() {
        Ok(mut registry) => match registry.get_mut(&id) {
            Some(state) => {
                state.x.profile = profile;
                state.y.profile = profile;
                0
            }
            None => -1,
        },
        Err(_) => -1,
    }
}

/// Apply a drag/wheel delta on both axes. Leftover delta on an axis chains to
/// the parent's same axis; at the root it becomes overscroll per the profile.
#[no_mangle]
pub extern "C" fn noctivue_gui_scroll2d_by(id: i32, dx: f64, dy: f64, seconds: f64) -> i32 {
    if !dx.is_finite() || !dy.is_finite() || !valid_time(seconds) {
        return -1;
    }
    let seconds = seconds.min(MAX_FRAME_SECONDS);
    let Ok(mut registry) = scrolls2d().lock() else {
        return -1;
    };
    if !registry.contains_key(&id) {
        return -1;
    }
    let (mut dx, mut dy) = (dx, dy);
    if registry[&id].x.profile.axis_lock {
        // Dominant-axis lock: a mostly-vertical drag must not drift sideways.
        if dy.abs() > dx.abs() * 3.0 {
            dx = 0.0;
        } else if dx.abs() > dy.abs() * 3.0 {
            dy = 0.0;
        }
    }
    let mut visited = Vec::new();
    let mut current = id;
    loop {
        if visited.contains(&current) {
            return -1;
        }
        visited.push(current);
        let Some(state) = registry.get_mut(&current) else {
            return -1;
        };
        dx = state.x.apply_input(dx, seconds);
        dy = state.y.apply_input(dy, seconds);
        let parent = state.parent;
        if dx.abs() <= f64::EPSILON && dy.abs() <= f64::EPSILON {
            return 0;
        }
        if parent == 0 {
            if dx.abs() > f64::EPSILON {
                state.x.absorb_overscroll(dx, seconds);
            }
            if dy.abs() > f64::EPSILON {
                state.y.absorb_overscroll(dy, seconds);
            }
            return 0;
        }
        current = parent;
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_scroll2d_tick(id: i32, seconds: f64) -> i32 {
    if !valid_time(seconds) {
        return -1;
    }
    let seconds = seconds.min(MAX_FRAME_SECONDS);
    match scrolls2d().lock() {
        Ok(mut registry) => match registry.get_mut(&id) {
            Some(state) => {
                state.x.tick(seconds);
                state.y.tick(seconds);
                0
            }
            None => -1,
        },
        Err(_) => -1,
    }
}

/// Start momentum on a 1-D scroller at `velocity` units/s (positive scrolls
/// toward larger offsets). Returns 0, or -1 for a bad id / non-finite value.
#[no_mangle]
pub extern "C" fn noctivue_gui_scroll_fling(id: i32, velocity: f64) -> i32 {
    if !velocity.is_finite() {
        return -1;
    }
    match scrolls().lock() {
        Ok(mut registry) => match registry.get_mut(&id) {
            Some(state) => {
                state.fling(velocity);
                0
            }
            None => -1,
        },
        Err(_) => -1,
    }
}

/// Start momentum on a 2-D scroller. Pass `0, 0` to stop it.
#[no_mangle]
pub extern "C" fn noctivue_gui_scroll2d_fling(id: i32, vx: f64, vy: f64) -> i32 {
    if !vx.is_finite() || !vy.is_finite() {
        return -1;
    }
    match scrolls2d().lock() {
        Ok(mut registry) => match registry.get_mut(&id) {
            Some(state) => {
                state.x.fling(vx);
                state.y.fling(vy);
                0
            }
            None => -1,
        },
        Err(_) => -1,
    }
}

fn read2d(id: i32, f: impl Fn(&Scroll2D) -> f64) -> f64 {
    match scrolls2d().lock() {
        Ok(registry) => registry.get(&id).map_or(f64::NAN, f),
        Err(_) => f64::NAN,
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_scroll2d_offset_x(id: i32) -> f64 {
    read2d(id, |s| s.x.offset)
}
#[no_mangle]
pub extern "C" fn noctivue_gui_scroll2d_offset_y(id: i32) -> f64 {
    read2d(id, |s| s.y.offset)
}
#[no_mangle]
pub extern "C" fn noctivue_gui_scroll2d_velocity_x(id: i32) -> f64 {
    read2d(id, |s| s.x.velocity)
}
#[no_mangle]
pub extern "C" fn noctivue_gui_scroll2d_velocity_y(id: i32) -> f64 {
    read2d(id, |s| s.y.velocity)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_scroll2d_is_valid(id: i32) -> i32 {
    match scrolls2d().lock() {
        Ok(registry) => i32::from(registry.contains_key(&id)),
        Err(_) => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_tracks_velocity_and_momentum_decays() {
        let mut state = ScrollState::new(0, 1000.0, 100.0);
        state.apply_input(80.0, 0.02);
        assert!(state.velocity > 0.0);
        let initial_velocity = state.velocity;
        state.tick(0.05);
        assert!(state.offset > 80.0);
        assert!(state.velocity < initial_velocity);
    }

    #[test]
    fn overscroll_springs_back_to_valid_range() {
        let mut state = ScrollState::new(0, 500.0, 100.0);
        state.absorb_overscroll(-30.0, 0.02);
        for _ in 0..300 {
            state.tick(0.016);
        }
        assert!(state.offset.abs() < 0.1);
        assert_eq!(state.velocity, 0.0);
    }

    #[test]
    fn child_passes_unconsumed_delta_to_parent() {
        let mut parent = ScrollState::new(0, 2000.0, 500.0);
        let mut child = ScrollState::new(0, 140.0, 100.0);
        let remaining = child.apply_input(60.0, 0.02);
        let remaining = parent.apply_input(remaining, 0.02);
        assert_eq!(child.offset, 40.0);
        assert_eq!(parent.offset, 20.0);
        assert_eq!(remaining, 0.0);
    }

    #[test]
    fn resize_clamps_offset() {
        let mut state = ScrollState::new(0, 1000.0, 200.0);
        state.offset = 700.0;
        state.set_metrics(400.0, 200.0);
        assert_eq!(state.offset, 200.0);
    }

    #[test]
    fn momentum_stops_at_scroll_bounds_and_keeps_content_visible() {
        let mut state = ScrollState::new(0, 1000.0, 100.0);
        state.offset = 899.0;
        state.velocity = 500.0;
        for _ in 0..600 {
            state.tick(0.016);
        }
        assert_eq!(state.offset, 900.0);
        assert_eq!(state.velocity, 0.0);

        state.offset = 1.0;
        state.velocity = -500.0;
        for _ in 0..600 {
            state.tick(0.016);
        }
        assert_eq!(state.offset, 0.0);
        assert_eq!(state.velocity, 0.0);
    }

    #[test]
    fn ffi_scroll_chains_nested_delta_and_rejects_invalid_input() {
        let parent = noctivue_gui_scroll_create(0, 2000.0, 500.0);
        let child = noctivue_gui_scroll_create(parent, 140.0, 100.0);
        assert!(parent > 0);
        assert!(child > 0);
        assert_eq!(noctivue_gui_scroll_by(child, 60.0, 0.02), 0);
        assert_eq!(noctivue_gui_scroll_offset(child), 40.0);
        assert_eq!(noctivue_gui_scroll_offset(parent), 20.0);
        assert_eq!(noctivue_gui_scroll_by(child, f64::NAN, 0.02), -1);
        assert_eq!(noctivue_gui_scroll_destroy(child), 0);
        assert_eq!(noctivue_gui_scroll_destroy(parent), 0);
    }

    fn fling(profile: i32) -> f64 {
        let id = noctivue_gui_scroll_create(0, 100000.0, 100.0);
        assert_eq!(noctivue_gui_scroll_set_profile(id, profile), 0);
        for _ in 0..6 {
            assert_eq!(noctivue_gui_scroll_by(id, 40.0, 0.016), 0);
        }
        for _ in 0..600 {
            noctivue_gui_scroll_tick(id, 0.016);
        }
        let offset = noctivue_gui_scroll_offset(id);
        noctivue_gui_scroll_destroy(id);
        offset
    }

    #[test]
    fn platform_profiles_change_fling_distance() {
        let apple = fling(1);
        let android = fling(2);
        let windows = fling(3);
        assert!(
            apple > android && android > windows,
            "{apple} {android} {windows}"
        );
        assert!(ScrollProfile::from_code(9).is_none());
        assert_eq!(noctivue_gui_scroll_set_profile(12345, 1), -1);
        assert_eq!(noctivue_gui_scroll_set_profile(1, 99), -1);
    }

    #[test]
    fn default_profile_matches_original_constants() {
        let d = ScrollProfile::DEFAULT;
        assert_eq!(
            (d.friction, d.max_overscroll, d.spring_stiffness),
            (4.2, 72.0, 180.0)
        );
        assert!(!d.rubber_band);
    }

    #[test]
    fn no_overscroll_profiles_hard_clamp_and_rubber_band_resists() {
        let hard = noctivue_gui_scroll_create(0, 200.0, 100.0);
        noctivue_gui_scroll_set_profile(hard, 4);
        noctivue_gui_scroll_by(hard, -80.0, 0.016);
        assert_eq!(noctivue_gui_scroll_offset(hard), 0.0);
        let rubber = noctivue_gui_scroll_create(0, 200.0, 100.0);
        noctivue_gui_scroll_set_profile(rubber, 1);
        noctivue_gui_scroll_by(rubber, -40.0, 0.016);
        let first = noctivue_gui_scroll_offset(rubber);
        noctivue_gui_scroll_by(rubber, -40.0, 0.016);
        let second_step = first - noctivue_gui_scroll_offset(rubber);
        assert!(
            first < 0.0 && second_step < 40.0 && second_step > 0.0,
            "resisted: {first} {second_step}"
        );
        for _ in 0..600 {
            noctivue_gui_scroll_tick(rubber, 0.016);
        }
        assert_eq!(
            noctivue_gui_scroll_offset(rubber),
            0.0,
            "springs back to the edge"
        );
    }

    #[test]
    fn scroll2d_scrolls_both_axes_and_clamps() {
        let id = noctivue_gui_scroll2d_create(0, 500.0, 900.0, 100.0, 300.0);
        assert!(id > 0);
        assert_eq!(noctivue_gui_scroll2d_by(id, 30.0, 50.0, 0.016), 0);
        assert_eq!(noctivue_gui_scroll2d_offset_x(id), 30.0);
        assert_eq!(noctivue_gui_scroll2d_offset_y(id), 50.0);
        noctivue_gui_scroll2d_by(id, 1e6, 1e6, 0.016);
        assert!(noctivue_gui_scroll2d_offset_x(id) >= 400.0);
        assert!(noctivue_gui_scroll2d_offset_y(id) >= 600.0);
        assert_eq!(
            noctivue_gui_scroll2d_set_metrics(id, 500.0, 900.0, 100.0, 300.0),
            0
        );
        assert_eq!(noctivue_gui_scroll2d_destroy(id), 0);
        assert!(noctivue_gui_scroll2d_offset_x(id).is_nan());
        assert_eq!(noctivue_gui_scroll2d_by(id, 1.0, 1.0, 0.016), -1);
    }

    #[test]
    fn scroll2d_chains_each_axis_to_parent_independently() {
        // Parent scrolls on both axes; child only has vertical room.
        let parent = noctivue_gui_scroll2d_create(0, 1000.0, 1000.0, 100.0, 100.0);
        let child = noctivue_gui_scroll2d_create(parent, 100.0, 300.0, 100.0, 100.0);
        noctivue_gui_scroll2d_by(child, 60.0, 50.0, 0.016);
        assert_eq!(noctivue_gui_scroll2d_offset_y(child), 50.0);
        assert_eq!(noctivue_gui_scroll2d_offset_x(child), 0.0);
        assert_eq!(
            noctivue_gui_scroll2d_offset_x(parent),
            60.0,
            "x leftover chains to parent"
        );
        assert_eq!(
            noctivue_gui_scroll2d_offset_y(parent),
            0.0,
            "y was consumed by child"
        );
        assert_eq!(noctivue_gui_scroll2d_create(9999, 1.0, 1.0, 1.0, 1.0), -1);
    }

    #[test]
    fn touch_profiles_axis_lock_dominant_drag() {
        let id = noctivue_gui_scroll2d_create(0, 500.0, 500.0, 100.0, 100.0);
        noctivue_gui_scroll2d_set_profile(id, 2);
        noctivue_gui_scroll2d_by(id, 5.0, 60.0, 0.016);
        assert_eq!(
            noctivue_gui_scroll2d_offset_x(id),
            0.0,
            "minor axis dropped"
        );
        assert_eq!(noctivue_gui_scroll2d_offset_y(id), 60.0);
        noctivue_gui_scroll2d_set_profile(id, 4);
        noctivue_gui_scroll2d_by(id, 5.0, 60.0, 0.016);
        assert_eq!(
            noctivue_gui_scroll2d_offset_x(id),
            5.0,
            "desktop profile keeps both axes"
        );
        assert_eq!(noctivue_gui_scroll2d_set_profile(id, 77), -1);
    }

    #[test]
    fn scroll_validity_tracks_lifecycle_and_destroyed_parents_detach_children() {
        let one_d = noctivue_gui_scroll_create(0, 100.0, 20.0);
        assert_eq!(noctivue_gui_scroll_is_valid(one_d), 1);
        assert_eq!(noctivue_gui_scroll_destroy(one_d), 0);
        assert_eq!(noctivue_gui_scroll_is_valid(one_d), 0);

        let parent = noctivue_gui_scroll2d_create(0, 500.0, 500.0, 100.0, 100.0);
        let child = noctivue_gui_scroll2d_create(parent, 300.0, 300.0, 100.0, 100.0);
        assert_eq!(noctivue_gui_scroll2d_is_valid(child), 1);
        assert_eq!(noctivue_gui_scroll2d_destroy(parent), 0);
        assert_eq!(noctivue_gui_scroll2d_is_valid(parent), 0);
        assert_eq!(noctivue_gui_scroll2d_by(child, 10.0, 10.0, 0.016), 0);
        assert_eq!(noctivue_gui_scroll2d_offset_x(child), 10.0);
        assert_eq!(noctivue_gui_scroll2d_destroy(child), 0);
        assert_eq!(noctivue_gui_scroll2d_is_valid(child), 0);
    }
}
