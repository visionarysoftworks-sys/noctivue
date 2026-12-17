use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};

const MAX_FRAME_SECONDS: f64 = 0.1;
const MAX_OVERSCROLL: f64 = 72.0;
const VELOCITY_TIME_CONSTANT: f64 = 0.08;
const SPRING_STIFFNESS: f64 = 180.0;
const SPRING_DAMPING: f64 = 24.0;
const FRICTION: f64 = 4.2;

#[derive(Clone, Debug)]
struct ScrollState {
    parent: i32,
    content_extent: f64,
    viewport_extent: f64,
    offset: f64,
    velocity: f64,
}

impl ScrollState {
    fn new(parent: i32, content_extent: f64, viewport_extent: f64) -> Self {
        Self {
            parent,
            content_extent,
            viewport_extent,
            offset: 0.0,
            velocity: 0.0,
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
        let current = self.offset.clamp(0.0, max_offset);
        let next = (current + delta).clamp(0.0, max_offset);
        let consumed = next - current;
        self.offset = next;
        if consumed.abs() > f64::EPSILON {
            let sample_velocity = consumed / seconds;
            let alpha = 1.0 - (-seconds / VELOCITY_TIME_CONSTANT).exp();
            self.velocity += alpha * (sample_velocity - self.velocity);
        } else {
            self.velocity = 0.0;
        }
        delta - consumed
    }

    fn absorb_overscroll(&mut self, delta: f64, seconds: f64) {
        self.offset =
            (self.offset + delta).clamp(-MAX_OVERSCROLL, self.max_offset() + MAX_OVERSCROLL);
        self.velocity = delta / seconds;
    }

    fn tick(&mut self, seconds: f64) {
        let max_offset = self.max_offset();
        if self.offset < 0.0 || self.offset > max_offset {
            let bound = if self.offset < 0.0 { 0.0 } else { max_offset };
            let acceleration =
                -SPRING_STIFFNESS * (self.offset - bound) - SPRING_DAMPING * self.velocity;
            self.velocity += acceleration * seconds;
            self.offset += self.velocity * seconds;
            self.offset = self
                .offset
                .clamp(-MAX_OVERSCROLL, max_offset + MAX_OVERSCROLL);
            if (self.offset - bound).abs() < 0.1 && self.velocity.abs() < 1.0 {
                self.offset = bound;
                self.velocity = 0.0;
            }
        } else {
            self.offset += self.velocity * seconds;
            self.velocity *= (-FRICTION * seconds).exp();
        }
    }
}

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
}
