//! Touch gesture recognizers (UI engine plan section 7).
//!
//! A platform-independent state machine turning raw pointer samples (touch,
//! pen, mouse) into gestures: tap / double / triple tap, long press, pan with
//! fling velocity, pinch with rotation, and two-finger tap. Time is supplied
//! by the caller in milliseconds, so recognition is deterministic and
//! testable; call [`Recognizer::tick`] regularly for time-driven gestures
//! (long press, delayed single tap).
//!
//! Pan deltas and fling velocities use the same sign convention as pointer
//! motion: a finger moving *down* gives positive `dy`. To drive a scroller,
//! feed it the negated values (content moves with the finger).
//!
//! Thresholds are in logical pixels / milliseconds. Platform presets use the
//! documented AOSP `ViewConfiguration` constants for Android; the other
//! presets are reasonable approximations and are meant to be refined with
//! device measurements (see `scroll_tune`).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerKind {
    Touch,
    Mouse,
    Pen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerSample {
    pub id: i32,
    pub phase: Phase,
    pub kind: PointerKind,
    pub x: f64,
    pub y: f64,
    pub time_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GestureConfig {
    /// Movement (px) before a touch/pen press becomes a pan.
    pub touch_slop: f64,
    /// Same for the mouse, which is far more precise.
    pub mouse_slop: f64,
    /// A press held this long becomes a long press; shorter is a tap.
    pub long_press_ms: f64,
    pub double_tap_ms: f64,
    pub double_tap_slop: f64,
    /// Flings slower than this (px/s) are plain pan ends.
    pub min_fling_velocity: f64,
    pub max_fling_velocity: f64,
    /// Velocity is estimated over this trailing window.
    pub velocity_window_ms: f64,
    /// Span change (px) before a two-finger gesture counts as a pinch.
    pub pinch_slop: f64,
    /// Rotation (radians) before a two-finger gesture counts as a rotation.
    pub rotate_slop: f64,
    pub rotation_enabled: bool,
    /// Hold single taps back until the double-tap window has passed.
    pub wait_for_double_tap: bool,
}

impl GestureConfig {
    pub const DEFAULT: Self = Self {
        touch_slop: 8.0,
        mouse_slop: 3.0,
        long_press_ms: 500.0,
        double_tap_ms: 300.0,
        double_tap_slop: 100.0,
        min_fling_velocity: 50.0,
        max_fling_velocity: 8000.0,
        velocity_window_ms: 100.0,
        pinch_slop: 8.0,
        rotate_slop: 0.05,
        rotation_enabled: true,
        wait_for_double_tap: false,
    };
    /// AOSP `ViewConfiguration`: touch slop 8 dp, long press 400 ms, double tap
    /// 300 ms, fling velocity 50..8000 dp/s.
    pub const ANDROID: Self = Self { long_press_ms: 400.0, ..Self::DEFAULT };
    /// Approximation of UIKit behaviour (no public constants): slightly larger
    /// slop, 500 ms long press.
    pub const APPLE: Self = Self { touch_slop: 10.0, double_tap_ms: 350.0, ..Self::DEFAULT };
    /// Windows: drag threshold 4 px, double-click time 500 ms.
    pub const WINDOWS: Self = Self { touch_slop: 10.0, mouse_slop: 4.0, double_tap_ms: 500.0, ..Self::DEFAULT };
    pub const LINUX: Self = Self { mouse_slop: 4.0, ..Self::DEFAULT };

    /// `0` default, `1` apple, `2` android, `3` windows, `4` linux
    /// (the same codes as scroll profiles).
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GestureEvent {
    Tap { x: f64, y: f64, count: u32 },
    LongPress { x: f64, y: f64 },
    PanStart { x: f64, y: f64 },
    PanUpdate { x: f64, y: f64, dx: f64, dy: f64, total_dx: f64, total_dy: f64 },
    PanEnd { x: f64, y: f64, vx: f64, vy: f64, fling: bool },
    PinchStart { cx: f64, cy: f64, span: f64 },
    /// `scale` / `rotation` are relative to the start of the gesture;
    /// `delta_*` relative to the previous update. Rotation is in radians,
    /// positive clockwise on screen (y down), unwrapped across ±π.
    PinchUpdate { cx: f64, cy: f64, scale: f64, delta_scale: f64, rotation: f64, delta_rotation: f64 },
    PinchEnd { cx: f64, cy: f64, scale: f64, rotation: f64 },
    TwoFingerTap { x: f64, y: f64 },
}

impl GestureEvent {
    /// Stable numeric code used by the C ABI.
    pub fn code(&self) -> i32 {
        match self {
            Self::Tap { .. } => 1,
            Self::LongPress { .. } => 2,
            Self::PanStart { .. } => 3,
            Self::PanUpdate { .. } => 4,
            Self::PanEnd { .. } => 5,
            Self::PinchStart { .. } => 6,
            Self::PinchUpdate { .. } => 7,
            Self::PinchEnd { .. } => 8,
            Self::TwoFingerTap { .. } => 9,
        }
    }

    /// Payload as documented in `docs/RUNTIME_ABI.md`.
    pub fn values(&self) -> [f64; 6] {
        match *self {
            Self::Tap { x, y, count } => [x, y, f64::from(count), 0.0, 0.0, 0.0],
            Self::LongPress { x, y } | Self::PanStart { x, y } | Self::TwoFingerTap { x, y } => [x, y, 0.0, 0.0, 0.0, 0.0],
            Self::PanUpdate { x, y, dx, dy, total_dx, total_dy } => [x, y, dx, dy, total_dx, total_dy],
            Self::PanEnd { x, y, vx, vy, fling } => [x, y, vx, vy, if fling { 1.0 } else { 0.0 }, 0.0],
            Self::PinchStart { cx, cy, span } => [cx, cy, span, 0.0, 0.0, 0.0],
            Self::PinchUpdate { cx, cy, scale, delta_scale, rotation, delta_rotation } => {
                [cx, cy, scale, delta_scale, rotation, delta_rotation]
            }
            Self::PinchEnd { cx, cy, scale, rotation } => [cx, cy, scale, rotation, 0.0, 0.0],
        }
    }
}

// ---------------------------------------------------------------------------
// Velocity estimation
// ---------------------------------------------------------------------------

/// Least-squares velocity over a trailing time window.
#[derive(Clone, Debug, Default)]
pub struct VelocityTracker {
    samples: Vec<(f64, f64, f64)>, // (time_ms, x, y)
}

/// If the pointer has not moved for this long before release, treat it as
/// stopped (same convention as Android's `VelocityTracker`).
const POINTER_STOPPED_MS: f64 = 40.0;
const MAX_SAMPLES: usize = 32;

impl VelocityTracker {
    pub fn reset(&mut self) {
        self.samples.clear();
    }

    pub fn add(&mut self, time_ms: f64, x: f64, y: f64) {
        if self.samples.len() == MAX_SAMPLES {
            self.samples.remove(0);
        }
        self.samples.push((time_ms, x, y));
    }

    /// Velocity in px/s at `now_ms`, from samples within `window_ms` of the
    /// newest one. `(0, 0)` when there is too little data or the pointer rested.
    pub fn velocity(&self, now_ms: f64, window_ms: f64) -> (f64, f64) {
        let Some(&(last_t, ..)) = self.samples.last() else {
            return (0.0, 0.0);
        };
        if now_ms - last_t > POINTER_STOPPED_MS {
            return (0.0, 0.0);
        }
        let recent: Vec<&(f64, f64, f64)> = self.samples.iter().filter(|s| last_t - s.0 <= window_ms).collect();
        if recent.len() < 2 {
            return (0.0, 0.0);
        }
        let n = recent.len() as f64;
        let mean_t = recent.iter().map(|s| s.0).sum::<f64>() / n;
        let var: f64 = recent.iter().map(|s| (s.0 - mean_t).powi(2)).sum();
        if var <= f64::EPSILON {
            return (0.0, 0.0);
        }
        let slope = |pick: fn(&(f64, f64, f64)) -> f64| {
            let mean = recent.iter().map(|s| pick(s)).sum::<f64>() / n;
            recent.iter().map(|s| (s.0 - mean_t) * (pick(s) - mean)).sum::<f64>() / var
        };
        (slope(|s| s.1) * 1000.0, slope(|s| s.2) * 1000.0)
    }
}

// ---------------------------------------------------------------------------
// Recognizer
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct Ptr {
    id: i32,
    kind: PointerKind,
    x: f64,
    y: f64,
    sx: f64,
    sy: f64,
    t_down: f64,
}

#[derive(Clone, Copy, Debug)]
enum State {
    Idle,
    Pressed { long_fired: bool },
    Panning { id: i32 },
    Transform {
        a: i32,
        b: i32,
        d0: f64,
        last_angle: f64,
        active: bool,
        scale: f64,
        rotation: f64,
        /// Scale / rotation as of the last *emitted* update, so that deltas
        /// chain from the start of the reported gesture.
        prev_scale: f64,
        prev_rotation: f64,
        moved: bool,
    },
    /// A multi-touch gesture ended with fingers still down: ignore them.
    Ignoring,
}

pub struct Recognizer {
    pub config: GestureConfig,
    state: State,
    ptrs: Vec<Ptr>,
    tracker: VelocityTracker,
    last_tap: Option<(f64, f64, f64, u32)>,
    pending_tap: Option<(f64, f64, f64)>,
    pan_last: (f64, f64),
    pan_total: (f64, f64),
    out: VecDeque<GestureEvent>,
}

fn dist(ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    ((ax - bx).powi(2) + (ay - by).powi(2)).sqrt()
}

fn wrap_angle(mut a: f64) -> f64 {
    use std::f64::consts::PI;
    while a > PI {
        a -= 2.0 * PI;
    }
    while a < -PI {
        a += 2.0 * PI;
    }
    a
}

impl Recognizer {
    pub fn new(config: GestureConfig) -> Self {
        Self {
            config,
            state: State::Idle,
            ptrs: Vec::new(),
            tracker: VelocityTracker::default(),
            last_tap: None,
            pending_tap: None,
            pan_last: (0.0, 0.0),
            pan_total: (0.0, 0.0),
            out: VecDeque::new(),
        }
    }

    pub fn poll(&mut self) -> Option<GestureEvent> {
        self.out.pop_front()
    }

    fn slop(&self, kind: PointerKind) -> f64 {
        match kind {
            PointerKind::Mouse => self.config.mouse_slop,
            _ => self.config.touch_slop,
        }
    }

    fn ptr(&self, id: i32) -> Option<&Ptr> {
        self.ptrs.iter().find(|p| p.id == id)
    }

    /// Time-driven gestures: long press and delayed single taps.
    pub fn tick(&mut self, now_ms: f64) {
        if let State::Pressed { long_fired: false } = self.state {
            if let [p] = self.ptrs[..] {
                if now_ms - p.t_down >= self.config.long_press_ms {
                    self.state = State::Pressed { long_fired: true };
                    self.out.push_back(GestureEvent::LongPress { x: p.x, y: p.y });
                    // A long press is never the first half of a double tap.
                    self.last_tap = None;
                }
            }
        }
        if let Some((x, y, t)) = self.pending_tap {
            if now_ms - t >= self.config.double_tap_ms {
                self.pending_tap = None;
                self.out.push_back(GestureEvent::Tap { x, y, count: 1 });
            }
        }
    }

    /// Absolute time (ms) at which `tick` will next produce an event, if any:
    /// a pending long press or a held-back single tap.
    pub fn next_deadline(&self) -> Option<f64> {
        let long_press = match (self.state, &self.ptrs[..]) {
            (State::Pressed { long_fired: false }, [p]) => Some(p.t_down + self.config.long_press_ms),
            _ => None,
        };
        let tap = self.pending_tap.map(|(_, _, t)| t + self.config.double_tap_ms);
        match (long_press, tap) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    pub fn pointer(&mut self, s: PointerSample) {
        match s.phase {
            Phase::Down => self.down(s),
            Phase::Move => self.moved(s),
            Phase::Up | Phase::Cancel => self.up(s),
        }
    }

    fn flush_pending_tap_unless_near(&mut self, x: f64, y: f64, now: f64) {
        if let Some((px, py, pt)) = self.pending_tap {
            let near = dist(x, y, px, py) <= self.config.double_tap_slop && now - pt <= self.config.double_tap_ms;
            if !near {
                self.pending_tap = None;
                self.out.push_back(GestureEvent::Tap { x: px, y: py, count: 1 });
            }
        }
    }

    fn down(&mut self, s: PointerSample) {
        if self.ptrs.iter().any(|p| p.id == s.id) {
            return;
        }
        self.ptrs.push(Ptr { id: s.id, kind: s.kind, x: s.x, y: s.y, sx: s.x, sy: s.y, t_down: s.time_ms });
        match (self.ptrs.len(), self.state) {
            (1, _) => {
                self.flush_pending_tap_unless_near(s.x, s.y, s.time_ms);
                self.state = State::Pressed { long_fired: false };
                self.tracker.reset();
                self.tracker.add(s.time_ms, s.x, s.y);
            }
            (2, State::Pressed { .. }) | (2, State::Panning { .. }) => {
                if let State::Panning { .. } = self.state {
                    let (x, y) = self.pan_last;
                    self.out.push_back(GestureEvent::PanEnd { x, y, vx: 0.0, vy: 0.0, fling: false });
                }
                self.pending_tap = None;
                self.last_tap = None;
                let (a, b) = (self.ptrs[0], self.ptrs[1]);
                self.state = State::Transform {
                    a: a.id,
                    b: b.id,
                    d0: dist(a.x, a.y, b.x, b.y).max(1.0),
                    last_angle: (b.y - a.y).atan2(b.x - a.x),
                    active: false,
                    scale: 1.0,
                    rotation: 0.0,
                    prev_scale: 1.0,
                    prev_rotation: 0.0,
                    moved: false,
                };
            }
            _ => {} // third+ pointers are ignored
        }
    }

    fn moved(&mut self, s: PointerSample) {
        let Some(p) = self.ptrs.iter_mut().find(|p| p.id == s.id) else {
            return;
        };
        p.x = s.x;
        p.y = s.y;
        let p = *p;
        match self.state {
            State::Pressed { long_fired: true } | State::Idle | State::Ignoring => {}
            State::Pressed { long_fired: false } => {
                self.tracker.add(s.time_ms, s.x, s.y);
                if dist(p.x, p.y, p.sx, p.sy) > self.slop(p.kind) {
                    self.state = State::Panning { id: p.id };
                    self.pan_last = (p.sx, p.sy);
                    self.pan_total = (0.0, 0.0);
                    self.pending_tap = None;
                    self.last_tap = None;
                    self.out.push_back(GestureEvent::PanStart { x: p.sx, y: p.sy });
                    self.pan_update(p.x, p.y);
                }
            }
            State::Panning { id } => {
                if id == p.id {
                    self.tracker.add(s.time_ms, s.x, s.y);
                    self.pan_update(p.x, p.y);
                }
            }
            State::Transform { a, b, d0, last_angle, mut active, scale: _, mut rotation, mut prev_scale, mut prev_rotation, mut moved } => {
                let (Some(pa), Some(pb)) = (self.ptr(a).copied(), self.ptr(b).copied()) else {
                    return;
                };
                let span = dist(pa.x, pa.y, pb.x, pb.y);
                let angle = (pb.y - pa.y).atan2(pb.x - pa.x);
                let delta_rot = wrap_angle(angle - last_angle);
                let new_scale = span / d0;
                let new_rotation = rotation + delta_rot;
                let (cx, cy) = ((pa.x + pb.x) / 2.0, (pa.y + pb.y) / 2.0);
                moved |= dist(pa.x, pa.y, pa.sx, pa.sy) > self.slop(pa.kind) || dist(pb.x, pb.y, pb.sx, pb.sy) > self.slop(pb.kind);
                if !active {
                    let span_change = (span - d0).abs();
                    let rotated = self.config.rotation_enabled && new_rotation.abs() >= self.config.rotate_slop;
                    if span_change >= self.config.pinch_slop || rotated {
                        active = true;
                        let (mid_x, mid_y) = ((pa.sx + pb.sx) / 2.0, (pa.sy + pb.sy) / 2.0);
                        self.out.push_back(GestureEvent::PinchStart { cx: mid_x, cy: mid_y, span: d0 });
                    }
                }
                if active {
                    let rot_out = if self.config.rotation_enabled { new_rotation } else { 0.0 };
                    self.out.push_back(GestureEvent::PinchUpdate {
                        cx,
                        cy,
                        scale: new_scale,
                        delta_scale: new_scale / prev_scale,
                        rotation: rot_out,
                        delta_rotation: rot_out - prev_rotation,
                    });
                    prev_scale = new_scale;
                    prev_rotation = rot_out;
                }
                let scale = new_scale;
                rotation = new_rotation;
                self.state = State::Transform { a, b, d0, last_angle: angle, active, scale, rotation, prev_scale, prev_rotation, moved };
            }
        }
    }

    fn pan_update(&mut self, x: f64, y: f64) {
        let (dx, dy) = (x - self.pan_last.0, y - self.pan_last.1);
        self.pan_total = (self.pan_total.0 + dx, self.pan_total.1 + dy);
        self.pan_last = (x, y);
        if dx != 0.0 || dy != 0.0 {
            self.out.push_back(GestureEvent::PanUpdate {
                x,
                y,
                dx,
                dy,
                total_dx: self.pan_total.0,
                total_dy: self.pan_total.1,
            });
        }
    }

    fn up(&mut self, s: PointerSample) {
        let Some(index) = self.ptrs.iter().position(|p| p.id == s.id) else {
            return;
        };
        let p = self.ptrs.remove(index);
        let cancelled = s.phase == Phase::Cancel;
        match self.state {
            State::Idle | State::Ignoring => {}
            State::Pressed { long_fired } => {
                let quick = s.time_ms - p.t_down < self.config.long_press_ms;
                let still = dist(s.x, s.y, p.sx, p.sy) <= self.slop(p.kind);
                if !cancelled && !long_fired && quick && still {
                    self.tap(s.x, s.y, s.time_ms);
                }
            }
            State::Panning { id } => {
                if id == p.id {
                    if cancelled {
                        let (x, y) = self.pan_last;
                        self.out.push_back(GestureEvent::PanEnd { x, y, vx: 0.0, vy: 0.0, fling: false });
                    } else {
                        self.tracker.add(s.time_ms, s.x, s.y);
                        self.pan_update(s.x, s.y);
                        let (mut vx, mut vy) = self.tracker.velocity(s.time_ms, self.config.velocity_window_ms);
                        let speed = (vx * vx + vy * vy).sqrt();
                        let fling = speed >= self.config.min_fling_velocity;
                        if !fling {
                            vx = 0.0;
                            vy = 0.0;
                        } else if speed > self.config.max_fling_velocity {
                            let k = self.config.max_fling_velocity / speed;
                            vx *= k;
                            vy *= k;
                        }
                        self.out.push_back(GestureEvent::PanEnd { x: s.x, y: s.y, vx, vy, fling });
                    }
                }
            }
            State::Transform { a, b, active, scale, rotation, moved, .. } => {
                let other = if p.id == a { self.ptr(b) } else { self.ptr(a) }.copied();
                let (cx, cy) = other.map_or((p.x, p.y), |o| ((o.x + p.x) / 2.0, (o.y + p.y) / 2.0));
                if active {
                    self.out.push_back(GestureEvent::PinchEnd {
                        cx,
                        cy,
                        scale,
                        rotation: if self.config.rotation_enabled { rotation } else { 0.0 },
                    });
                } else if !moved && !cancelled && s.time_ms - p.t_down < self.config.long_press_ms {
                    self.out.push_back(GestureEvent::TwoFingerTap { x: cx, y: cy });
                }
                self.state = State::Ignoring;
            }
        }
        if self.ptrs.is_empty() {
            self.state = State::Idle;
        } else if matches!(self.state, State::Pressed { .. } | State::Panning { .. }) {
            // A non-primary pointer lifted: stay in the current gesture.
        }
    }

    fn tap(&mut self, x: f64, y: f64, now: f64) {
        let count = match self.last_tap {
            Some((lx, ly, lt, c)) if now - lt <= self.config.double_tap_ms && dist(x, y, lx, ly) <= self.config.double_tap_slop => {
                (c + 1).min(3)
            }
            _ => 1,
        };
        self.last_tap = Some((x, y, now, if count >= 3 { 0 } else { count }));
        if count > 1 {
            self.pending_tap = None;
            self.out.push_back(GestureEvent::Tap { x, y, count });
        } else if self.config.wait_for_double_tap {
            self.pending_tap = Some((x, y, now));
        } else {
            self.out.push_back(GestureEvent::Tap { x, y, count: 1 });
        }
    }
}

// ---------------------------------------------------------------------------
// C ABI
// ---------------------------------------------------------------------------

struct Slot {
    recognizer: Recognizer,
    last: Option<GestureEvent>,
    /// Newest timestamp fed in, and the one at the previous `drive` call.
    now_ms: f64,
    last_drive_ms: f64,
}

static NEXT_ID: AtomicI32 = AtomicI32::new(1);
static SLOTS: OnceLock<Mutex<HashMap<i32, Slot>>> = OnceLock::new();

fn slots() -> &'static Mutex<HashMap<i32, Slot>> {
    SLOTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn with_slot<R>(id: i32, f: impl FnOnce(&mut Slot) -> R) -> Option<R> {
    slots().lock().ok()?.get_mut(&id).map(f)
}

/// Create a recognizer with a platform preset (see `GestureConfig::from_code`).
/// Returns its id, or `-1`.
#[no_mangle]
pub extern "C" fn noctivue_gui_gesture_create(profile: i32) -> i32 {
    let Some(config) = GestureConfig::from_code(profile) else {
        return -1;
    };
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    if id <= 0 {
        return -1;
    }
    match slots().lock() {
        Ok(mut map) => {
            map.insert(id, Slot { recognizer: Recognizer::new(config), last: None, now_ms: 0.0, last_drive_ms: 0.0 });
            id
        }
        Err(_) => -1,
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_gesture_destroy(id: i32) -> i32 {
    match slots().lock() {
        Ok(mut map) => {
            if map.remove(&id).is_some() {
                0
            } else {
                -1
            }
        }
        Err(_) => -1,
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_gesture_is_valid(id: i32) -> i32 {
    match slots().lock() {
        Ok(map) => i32::from(map.contains_key(&id)),
        Err(_) => 0,
    }
}

/// Setter for threshold `key` (see `noctivue_gui_gesture_set_option`), or `None`.
pub fn set_config_option(_config: &mut GestureConfig, key: i32) -> Option<fn(&mut GestureConfig, f64)> {
    Some(match key {
        0 => |c, v| c.touch_slop = v,
        1 => |c, v| c.mouse_slop = v,
        2 => |c, v| c.long_press_ms = v,
        3 => |c, v| c.double_tap_ms = v,
        4 => |c, v| c.double_tap_slop = v,
        5 => |c, v| c.min_fling_velocity = v,
        6 => |c, v| c.max_fling_velocity = v,
        7 => |c, v| c.velocity_window_ms = v,
        8 => |c, v| c.pinch_slop = v,
        9 => |c, v| c.rotate_slop = v,
        10 => |c, v| c.rotation_enabled = v != 0.0,
        11 => |c, v| c.wait_for_double_tap = v != 0.0,
        _ => return None,
    })
}

/// Tune one threshold. Keys: `0` touch slop, `1` mouse slop, `2` long press
/// ms, `3` double-tap ms, `4` double-tap slop, `5` min fling velocity,
/// `6` max fling velocity, `7` velocity window ms, `8` pinch slop,
/// `9` rotate slop (rad), `10` rotation enabled (0/1), `11` wait for double tap (0/1).
#[no_mangle]
pub extern "C" fn noctivue_gui_gesture_set_option(id: i32, key: i32, value: f64) -> i32 {
    if !value.is_finite() || value < 0.0 {
        return -1;
    }
    with_slot(id, |slot| match set_config_option(&mut slot.recognizer.config, key) {
        Some(apply) => {
            apply(&mut slot.recognizer.config, value);
            0
        }
        None => -1,
    })
    .unwrap_or(-1)
}

/// Feed one pointer sample. `phase`: 0 down, 1 move, 2 up, 3 cancel;
/// `kind`: 0 touch, 1 mouse, 2 pen. Returns 0 or `-1`.
#[no_mangle]
pub extern "C" fn noctivue_gui_gesture_pointer(
    id: i32,
    pointer_id: i32,
    phase: i32,
    kind: i32,
    x: f64,
    y: f64,
    time_ms: f64,
) -> i32 {
    let phase = match phase {
        0 => Phase::Down,
        1 => Phase::Move,
        2 => Phase::Up,
        3 => Phase::Cancel,
        _ => return -1,
    };
    let kind = match kind {
        0 => PointerKind::Touch,
        1 => PointerKind::Mouse,
        2 => PointerKind::Pen,
        _ => return -1,
    };
    if ![x, y, time_ms].iter().all(|v| v.is_finite()) {
        return -1;
    }
    with_slot(id, |slot| {
        slot.now_ms = slot.now_ms.max(time_ms);
        slot.recognizer.pointer(PointerSample { id: pointer_id, phase, kind, x, y, time_ms });
        0
    })
    .unwrap_or(-1)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_gesture_tick(id: i32, time_ms: f64) -> i32 {
    if !time_ms.is_finite() {
        return -1;
    }
    with_slot(id, |slot| {
        slot.now_ms = slot.now_ms.max(time_ms);
        slot.recognizer.tick(time_ms);
        0
    })
    .unwrap_or(-1)
}

/// Absolute time (ms, same clock as the samples) at which `tick` will next
/// produce an event (a pending long press or delayed single tap), or `NaN`
/// when nothing is time-driven right now. Lets hosts sleep exactly that long.
#[no_mangle]
pub extern "C" fn noctivue_gui_gesture_next_deadline(id: i32) -> f64 {
    with_slot(id, |slot| slot.recognizer.next_deadline().unwrap_or(f64::NAN)).unwrap_or(f64::NAN)
}

/// Pop the next gesture: returns its code (`1` tap, `2` long press, `3` pan
/// start, `4` pan update, `5` pan end, `6` pinch start, `7` pinch update,
/// `8` pinch end, `9` two-finger tap), `0` when none, `-1` for a bad id.
/// Read its payload with `noctivue_gui_gesture_value`.
#[no_mangle]
pub extern "C" fn noctivue_gui_gesture_poll(id: i32) -> i32 {
    with_slot(id, |slot| {
        slot.last = slot.recognizer.poll();
        slot.last.map_or(0, |event| event.code())
    })
    .unwrap_or(-1)
}

/// Payload value `index` (0..6) of the gesture last returned by `poll`.
/// Layouts: tap `[x, y, count]`; long press / pan start / two-finger tap
/// `[x, y]`; pan update `[x, y, dx, dy, total_dx, total_dy]`; pan end
/// `[x, y, vx, vy, fling]`; pinch start `[cx, cy, span]`; pinch update
/// `[cx, cy, scale, delta_scale, rotation, delta_rotation]`; pinch end
/// `[cx, cy, scale, rotation]`. `NaN` when there is no current event.
#[no_mangle]
pub extern "C" fn noctivue_gui_gesture_value(id: i32, index: i32) -> f64 {
    if !(0..6).contains(&index) {
        return f64::NAN;
    }
    with_slot(id, |slot| slot.last.map_or(f64::NAN, |event| event.values()[index as usize])).unwrap_or(f64::NAN)
}

/// Drive a 2-D scroller from a recognizer: pan updates scroll the content with
/// the finger, a pan end starts momentum from the measured release velocity
/// (zero when it was not a fling), and pan start stops any running momentum.
/// All other gestures stay queued, in order, for `noctivue_gui_gesture_poll`.
/// Returns the number of pan events applied, or `-1` for a bad id.
#[no_mangle]
pub extern "C" fn noctivue_gui_gesture_drive_scroll2d(gesture_id: i32, scroll_id: i32) -> i32 {
    use crate::gui_scroll::{noctivue_gui_scroll2d_by, noctivue_gui_scroll2d_fling};
    let Ok(mut map) = slots().lock() else {
        return -1;
    };
    let Some(slot) = map.get_mut(&gesture_id) else {
        return -1;
    };
    // Unknown scrollers read back NaN.
    if crate::gui_scroll::noctivue_gui_scroll2d_offset_x(scroll_id).is_nan() {
        return -1;
    }
    let dt = ((slot.now_ms - slot.last_drive_ms) / 1000.0).clamp(0.001, 0.05);
    slot.last_drive_ms = slot.now_ms;
    let events: Vec<GestureEvent> = std::iter::from_fn(|| slot.recognizer.poll()).collect();
    let mut applied = 0;
    let mut passthrough = VecDeque::new();
    for event in events {
        match event {
            GestureEvent::PanStart { .. } => {
                noctivue_gui_scroll2d_fling(scroll_id, 0.0, 0.0);
                applied += 1;
            }
            // Content follows the finger, so scroll offsets move opposite to it.
            GestureEvent::PanUpdate { dx, dy, .. } => {
                noctivue_gui_scroll2d_by(scroll_id, -dx, -dy, dt);
                applied += 1;
            }
            GestureEvent::PanEnd { vx, vy, fling, .. } => {
                let (vx, vy) = if fling { (-vx, -vy) } else { (0.0, 0.0) };
                noctivue_gui_scroll2d_fling(scroll_id, vx, vy);
                applied += 1;
            }
            other => passthrough.push_back(other),
        }
    }
    // Put the untouched gestures back at the front, preserving order.
    passthrough.append(&mut slot.recognizer.out);
    slot.recognizer.out = passthrough;
    applied
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(id: i32, phase: Phase, x: f64, y: f64, t: f64) -> PointerSample {
        PointerSample { id, phase, kind: PointerKind::Touch, x, y, time_ms: t }
    }

    fn drain(r: &mut Recognizer) -> Vec<GestureEvent> {
        std::iter::from_fn(|| r.poll()).collect()
    }

    fn rec() -> Recognizer {
        Recognizer::new(GestureConfig::DEFAULT)
    }

    /// One-finger drag from `(x0, y0)` with constant velocity, sampled every `dt` ms.
    fn drag(r: &mut Recognizer, t0: f64, dx_per_ms: f64, dy_per_ms: f64, steps: usize, dt: f64) -> f64 {
        let (x0, y0) = (100.0, 100.0);
        r.pointer(s(1, Phase::Down, x0, y0, t0));
        let mut t = t0;
        for i in 1..=steps {
            t = t0 + i as f64 * dt;
            r.pointer(s(1, Phase::Move, x0 + dx_per_ms * (t - t0), y0 + dy_per_ms * (t - t0), t));
        }
        t
    }

    #[test]
    fn quick_press_inside_slop_is_a_tap() {
        let mut r = rec();
        r.pointer(s(1, Phase::Down, 50.0, 60.0, 0.0));
        r.pointer(s(1, Phase::Move, 52.0, 61.0, 30.0));
        r.pointer(s(1, Phase::Up, 52.0, 61.0, 80.0));
        assert_eq!(drain(&mut r), vec![GestureEvent::Tap { x: 52.0, y: 61.0, count: 1 }]);
    }

    #[test]
    fn double_and_triple_taps_count_up_and_far_taps_do_not() {
        let mut r = rec();
        let tap = |r: &mut Recognizer, x: f64, t: f64| {
            r.pointer(s(1, Phase::Down, x, 10.0, t));
            r.pointer(s(1, Phase::Up, x, 10.0, t + 40.0));
        };
        tap(&mut r, 10.0, 0.0);
        tap(&mut r, 14.0, 150.0);
        tap(&mut r, 12.0, 300.0);
        tap(&mut r, 12.0, 450.0); // fourth starts a new sequence
        let counts: Vec<u32> = drain(&mut r).iter().map(|e| if let GestureEvent::Tap { count, .. } = e { *count } else { 0 }).collect();
        assert_eq!(counts, vec![1, 2, 3, 1]);
        let mut r = rec();
        tap(&mut r, 10.0, 0.0);
        tap(&mut r, 400.0, 100.0); // too far apart
        let counts: Vec<u32> = drain(&mut r).iter().map(|e| if let GestureEvent::Tap { count, .. } = e { *count } else { 0 }).collect();
        assert_eq!(counts, vec![1, 1]);
        let mut r = rec();
        tap(&mut r, 10.0, 0.0);
        tap(&mut r, 10.0, 900.0); // too slow
        let counts: Vec<u32> = drain(&mut r).iter().map(|e| if let GestureEvent::Tap { count, .. } = e { *count } else { 0 }).collect();
        assert_eq!(counts, vec![1, 1]);
    }

    #[test]
    fn wait_for_double_tap_delays_single_and_replaces_it_for_doubles() {
        let mut cfg = GestureConfig::DEFAULT;
        cfg.wait_for_double_tap = true;
        let mut r = Recognizer::new(cfg);
        r.pointer(s(1, Phase::Down, 5.0, 5.0, 0.0));
        r.pointer(s(1, Phase::Up, 5.0, 5.0, 50.0));
        assert!(drain(&mut r).is_empty(), "single tap is held back");
        r.tick(200.0);
        assert!(drain(&mut r).is_empty());
        r.tick(360.0);
        assert_eq!(drain(&mut r), vec![GestureEvent::Tap { x: 5.0, y: 5.0, count: 1 }]);
        // Double: only Tap(2), never a late Tap(1).
        r.pointer(s(1, Phase::Down, 5.0, 5.0, 1000.0));
        r.pointer(s(1, Phase::Up, 5.0, 5.0, 1040.0));
        r.pointer(s(1, Phase::Down, 6.0, 5.0, 1150.0));
        r.pointer(s(1, Phase::Up, 6.0, 5.0, 1190.0));
        r.tick(2000.0);
        assert_eq!(drain(&mut r), vec![GestureEvent::Tap { x: 6.0, y: 5.0, count: 2 }]);
        // A press elsewhere flushes the pending single tap immediately.
        r.pointer(s(1, Phase::Down, 5.0, 5.0, 3000.0));
        r.pointer(s(1, Phase::Up, 5.0, 5.0, 3030.0));
        r.pointer(s(1, Phase::Down, 500.0, 500.0, 3100.0));
        assert_eq!(drain(&mut r), vec![GestureEvent::Tap { x: 5.0, y: 5.0, count: 1 }]);
    }

    #[test]
    fn long_press_fires_on_tick_and_suppresses_tap_and_pan() {
        let mut r = rec();
        r.pointer(s(1, Phase::Down, 30.0, 40.0, 0.0));
        r.tick(300.0);
        assert!(drain(&mut r).is_empty());
        r.tick(520.0);
        assert_eq!(drain(&mut r), vec![GestureEvent::LongPress { x: 30.0, y: 40.0 }]);
        r.tick(900.0);
        r.pointer(s(1, Phase::Move, 90.0, 90.0, 950.0));
        r.pointer(s(1, Phase::Up, 90.0, 90.0, 1000.0));
        assert!(drain(&mut r).is_empty(), "no tap or pan after a long press");
        // A press that is simply held too long without a tick is not a tap either.
        r.pointer(s(1, Phase::Down, 30.0, 40.0, 2000.0));
        r.pointer(s(1, Phase::Up, 30.0, 40.0, 2700.0));
        assert!(drain(&mut r).is_empty());
    }

    #[test]
    fn android_preset_long_press_is_400ms() {
        let mut r = Recognizer::new(GestureConfig::ANDROID);
        r.pointer(s(1, Phase::Down, 0.0, 0.0, 0.0));
        r.tick(410.0);
        assert!(matches!(drain(&mut r)[..], [GestureEvent::LongPress { .. }]));
    }

    #[test]
    fn movement_inside_slop_is_not_a_pan_and_outside_is() {
        let mut r = rec();
        r.pointer(s(1, Phase::Down, 100.0, 100.0, 0.0));
        r.pointer(s(1, Phase::Move, 105.0, 104.0, 16.0)); // 6.4 px < 8
        assert!(drain(&mut r).is_empty());
        r.pointer(s(1, Phase::Move, 112.0, 100.0, 32.0)); // 12 px > 8
        let events = drain(&mut r);
        assert_eq!(events[0], GestureEvent::PanStart { x: 100.0, y: 100.0 });
        assert!(matches!(events[1], GestureEvent::PanUpdate { total_dx, total_dy, .. } if total_dx == 12.0 && total_dy == 0.0));
        // Mouse uses the smaller slop.
        let mut r = rec();
        let mouse = |phase, x, y, t| PointerSample { id: 9, phase, kind: PointerKind::Mouse, x, y, time_ms: t };
        r.pointer(mouse(Phase::Down, 0.0, 0.0, 0.0));
        r.pointer(mouse(Phase::Move, 4.0, 0.0, 10.0));
        assert!(matches!(drain(&mut r)[0], GestureEvent::PanStart { .. }));
    }

    #[test]
    fn pan_updates_sum_to_total_and_fling_velocity_is_measured() {
        let mut r = rec();
        // 1.0 px/ms right, 0.5 px/ms down, 16 ms frames, 20 frames.
        let t = drag(&mut r, 0.0, 1.0, 0.5, 20, 16.0);
        r.pointer(s(1, Phase::Up, 100.0 + 1.0 * (t + 4.0), 100.0 + 0.5 * (t + 4.0), t + 4.0));
        let events = drain(&mut r);
        let mut total = (0.0, 0.0);
        let mut last_total = (0.0, 0.0);
        for e in &events {
            if let GestureEvent::PanUpdate { dx, dy, total_dx, total_dy, .. } = e {
                total.0 += dx;
                total.1 += dy;
                last_total = (*total_dx, *total_dy);
            }
        }
        assert!((total.0 - last_total.0).abs() < 1e-9 && (total.1 - last_total.1).abs() < 1e-9);
        let Some(GestureEvent::PanEnd { vx, vy, fling, .. }) = events.last().copied() else { panic!("{events:?}") };
        assert!(fling);
        assert!((vx - 1000.0).abs() < 5.0 && (vy - 500.0).abs() < 5.0, "v = ({vx}, {vy})");
    }

    #[test]
    fn velocity_ignores_old_samples_and_zero_when_pointer_rested() {
        // Fast then stopped for 100 ms before release: no fling.
        let mut r = rec();
        let t = drag(&mut r, 0.0, 2.0, 0.0, 10, 16.0);
        r.pointer(s(1, Phase::Up, 100.0 + 2.0 * t, 100.0, t + 100.0));
        let Some(GestureEvent::PanEnd { fling, vx, .. }) = drain(&mut r).last().copied() else { panic!() };
        assert!(!fling && vx == 0.0);
        // Slow drag, then a fast flick at the end: only the flick counts.
        let mut r = rec();
        r.pointer(s(1, Phase::Down, 0.0, 0.0, 0.0));
        for i in 1..=20 {
            r.pointer(s(1, Phase::Move, i as f64 * 0.2, 0.0, i as f64 * 16.0)); // ~12 px/s
        }
        let base = 320.0;
        for i in 1..=5 {
            r.pointer(s(1, Phase::Move, 4.0 + i as f64 * 20.0, 0.0, base + i as f64 * 16.0)); // 1250 px/s
        }
        r.pointer(s(1, Phase::Up, 104.0, 0.0, base + 84.0));
        let Some(GestureEvent::PanEnd { vx, fling, .. }) = drain(&mut r).last().copied() else { panic!() };
        assert!(fling && vx > 1100.0 && vx < 1350.0, "vx = {vx}");
    }

    #[test]
    fn slow_release_is_not_a_fling_and_fast_is_clamped() {
        let mut r = rec();
        let t = drag(&mut r, 0.0, 0.03, 0.0, 30, 16.0); // 30 px/s < 50
        r.pointer(s(1, Phase::Up, 100.0 + 0.03 * t, 100.0, t + 2.0));
        let Some(GestureEvent::PanEnd { fling, vx, vy, .. }) = drain(&mut r).last().copied() else { panic!() };
        assert!(!fling && vx == 0.0 && vy == 0.0);
        let mut r = rec();
        let t = drag(&mut r, 0.0, 30.0, 0.0, 10, 8.0); // 30000 px/s
        r.pointer(s(1, Phase::Up, 100.0 + 30.0 * t, 100.0, t + 2.0));
        let Some(GestureEvent::PanEnd { vx, fling, .. }) = drain(&mut r).last().copied() else { panic!() };
        assert!(fling && (vx - 8000.0).abs() < 1e-6, "clamped to max, got {vx}");
    }

    #[test]
    fn velocity_tracker_fits_noisy_motion() {
        let mut t = VelocityTracker::default();
        // 800 px/s with ±1.5 px deterministic jitter.
        for i in 0..8 {
            let jitter = if i % 2 == 0 { 1.5 } else { -1.5 };
            t.add(i as f64 * 12.0, 0.8 * i as f64 * 12.0 + jitter, 0.0);
        }
        let (vx, vy) = t.velocity(84.0, 100.0);
        assert!((vx - 800.0).abs() < 60.0 && vy == 0.0, "vx = {vx}");
        assert_eq!(VelocityTracker::default().velocity(0.0, 100.0), (0.0, 0.0));
    }

    #[test]
    fn cancel_ends_pan_without_fling() {
        let mut r = rec();
        let t = drag(&mut r, 0.0, 1.0, 0.0, 10, 16.0);
        drain(&mut r);
        r.pointer(s(1, Phase::Cancel, 0.0, 0.0, t + 4.0));
        assert!(matches!(drain(&mut r)[..], [GestureEvent::PanEnd { fling: false, vx, .. }] if vx == 0.0));
        // And a cancelled press is not a tap.
        r.pointer(s(1, Phase::Down, 1.0, 1.0, 1000.0));
        r.pointer(s(1, Phase::Cancel, 1.0, 1.0, 1020.0));
        assert!(drain(&mut r).is_empty());
    }

    fn pinch(r: &mut Recognizer, spans: &[(f64, f64)], t0: f64) -> f64 {
        // Two fingers on a horizontal line centered at (200, 200); `spans` are
        // (half_span, angle) pairs.
        let at = |half: f64, angle: f64, sign: f64| (200.0 + sign * half * angle.cos(), 200.0 + sign * half * angle.sin());
        let (h0, a0) = spans[0];
        let (ax, ay) = at(h0, a0, -1.0);
        let (bx, by) = at(h0, a0, 1.0);
        r.pointer(s(1, Phase::Down, ax, ay, t0));
        r.pointer(s(2, Phase::Down, bx, by, t0 + 1.0));
        let mut t = t0 + 1.0;
        for &(h, a) in &spans[1..] {
            t += 16.0;
            let (ax, ay) = at(h, a, -1.0);
            let (bx, by) = at(h, a, 1.0);
            r.pointer(s(1, Phase::Move, ax, ay, t));
            r.pointer(s(2, Phase::Move, bx, by, t));
        }
        t
    }

    #[test]
    fn pinch_out_reports_scale_relative_to_start() {
        let mut r = rec();
        let spans: Vec<(f64, f64)> = (0..=10).map(|i| (50.0 + i as f64 * 5.0, 0.0)).collect(); // 50 -> 100 half span
        let t = pinch(&mut r, &spans, 0.0);
        let events = drain(&mut r);
        assert!(matches!(events[0], GestureEvent::PinchStart { span, .. } if (span - 100.0).abs() < 1e-9));
        let updates: Vec<&GestureEvent> = events.iter().filter(|e| matches!(e, GestureEvent::PinchUpdate { .. })).collect();
        let Some(GestureEvent::PinchUpdate { scale, rotation, cx, cy, .. }) = updates.last().copied().copied() else { panic!() };
        assert!((scale - 2.0).abs() < 1e-9 && rotation.abs() < 1e-9 && (cx - 200.0).abs() < 1e-9 && (cy - 200.0).abs() < 1e-9);
        // delta_scale multiplies up to the total scale.
        let product: f64 = updates.iter().map(|e| if let GestureEvent::PinchUpdate { delta_scale, .. } = e { *delta_scale } else { 1.0 }).product();
        assert!((product - 2.0).abs() < 1e-9);
        assert!(matches!(updates[0], GestureEvent::PinchUpdate { delta_scale, scale, .. } if (delta_scale - scale).abs() < 1e-12), "first delta is relative to the gesture start");
        r.pointer(s(1, Phase::Up, 150.0, 200.0, t + 10.0));
        assert!(matches!(drain(&mut r)[..], [GestureEvent::PinchEnd { scale, .. }] if (scale - 2.0).abs() < 1e-9));
        // Remaining finger is ignored until it lifts: no tap, no pan.
        r.pointer(s(2, Phase::Move, 400.0, 400.0, t + 30.0));
        r.pointer(s(2, Phase::Up, 400.0, 400.0, t + 40.0));
        assert!(drain(&mut r).is_empty());
        // And a fresh gesture works again afterwards.
        r.pointer(s(1, Phase::Down, 5.0, 5.0, t + 500.0));
        r.pointer(s(1, Phase::Up, 5.0, 5.0, t + 540.0));
        assert!(matches!(drain(&mut r)[..], [GestureEvent::Tap { .. }]));
    }

    #[test]
    fn rotation_is_unwrapped_across_pi_and_can_be_disabled() {
        use std::f64::consts::PI;
        // Rotate two fingers 270 degrees clockwise in 5-degree steps.
        let spans: Vec<(f64, f64)> = (0..=54).map(|i| (60.0, i as f64 * 5.0_f64.to_radians())).collect();
        let mut r = rec();
        pinch(&mut r, &spans, 0.0);
        let events = drain(&mut r);
        let Some(GestureEvent::PinchUpdate { rotation, scale, .. }) = events.iter().rev().find(|e| matches!(e, GestureEvent::PinchUpdate { .. })).copied() else { panic!() };
        assert!((rotation - 1.5 * PI).abs() < 1e-6, "rotation {rotation}");
        assert!((scale - 1.0).abs() < 1e-9);
        let mut cfg = GestureConfig::DEFAULT;
        cfg.rotation_enabled = false;
        let mut r = Recognizer::new(cfg);
        pinch(&mut r, &spans, 0.0);
        assert!(drain(&mut r).is_empty(), "pure rotation is not a gesture when disabled");
    }

    #[test]
    fn two_finger_tap_and_pan_to_pinch_handoff() {
        let mut r = rec();
        r.pointer(s(1, Phase::Down, 100.0, 100.0, 0.0));
        r.pointer(s(2, Phase::Down, 160.0, 100.0, 5.0));
        r.pointer(s(1, Phase::Up, 100.0, 100.0, 60.0));
        assert_eq!(drain(&mut r), vec![GestureEvent::TwoFingerTap { x: 130.0, y: 100.0 }]);
        r.pointer(s(2, Phase::Up, 160.0, 100.0, 70.0));
        assert!(drain(&mut r).is_empty());
        // Panning, then a second finger lands: pan ends without fling, pinch begins.
        let mut r = rec();
        drag(&mut r, 0.0, 1.0, 0.0, 10, 16.0);
        drain(&mut r);
        r.pointer(s(2, Phase::Down, 300.0, 100.0, 170.0));
        assert!(matches!(drain(&mut r)[..], [GestureEvent::PanEnd { fling: false, .. }]));
    }

    #[test]
    fn extra_pointers_and_duplicate_downs_are_ignored() {
        let mut r = rec();
        r.pointer(s(1, Phase::Down, 0.0, 0.0, 0.0));
        r.pointer(s(1, Phase::Down, 0.0, 0.0, 1.0)); // duplicate
        r.pointer(s(2, Phase::Down, 50.0, 0.0, 2.0));
        r.pointer(s(3, Phase::Down, 90.0, 0.0, 3.0)); // third finger
        r.pointer(s(9, Phase::Move, 1.0, 1.0, 4.0)); // unknown pointer
        r.pointer(s(9, Phase::Up, 1.0, 1.0, 5.0));
        r.pointer(s(3, Phase::Up, 90.0, 0.0, 6.0));
        r.pointer(s(2, Phase::Up, 50.0, 0.0, 7.0));
        r.pointer(s(1, Phase::Up, 0.0, 0.0, 8.0));
        let events = drain(&mut r);
        assert!(events.iter().all(|e| !matches!(e, GestureEvent::Tap { .. } | GestureEvent::PanStart { .. })), "{events:?}");
    }

    #[test]
    fn abi_round_trip_and_validation() {
        assert_eq!(noctivue_gui_gesture_create(99), -1);
        let id = noctivue_gui_gesture_create(2);
        assert!(id > 0);
        assert_eq!(noctivue_gui_gesture_is_valid(id), 1);
        assert_eq!(noctivue_gui_gesture_pointer(id, 1, 0, 0, 10.0, 20.0, 0.0), 0);
        assert_eq!(noctivue_gui_gesture_pointer(id, 1, 2, 0, 10.0, 20.0, 50.0), 0);
        assert_eq!(noctivue_gui_gesture_poll(id), 1);
        assert_eq!((noctivue_gui_gesture_value(id, 0), noctivue_gui_gesture_value(id, 1), noctivue_gui_gesture_value(id, 2)), (10.0, 20.0, 1.0));
        assert_eq!(noctivue_gui_gesture_poll(id), 0);
        assert!(noctivue_gui_gesture_value(id, 0).is_nan(), "no current event");
        assert!(noctivue_gui_gesture_value(id, 9).is_nan());
        // Long press via tick, with the Android 400 ms preset.
        noctivue_gui_gesture_pointer(id, 1, 0, 0, 1.0, 1.0, 1000.0);
        assert_eq!(noctivue_gui_gesture_tick(id, 1410.0), 0);
        assert_eq!(noctivue_gui_gesture_poll(id), 2);
        assert_eq!(noctivue_gui_gesture_set_option(id, 2, 900.0), 0);
        assert_eq!(noctivue_gui_gesture_set_option(id, 99, 1.0), -1);
        assert_eq!(noctivue_gui_gesture_set_option(id, 2, f64::NAN), -1);
        assert_eq!(noctivue_gui_gesture_pointer(id, 1, 7, 0, 0.0, 0.0, 0.0), -1);
        assert_eq!(noctivue_gui_gesture_pointer(id, 1, 0, 7, 0.0, 0.0, 0.0), -1);
        assert_eq!(noctivue_gui_gesture_pointer(id, 1, 0, 0, f64::INFINITY, 0.0, 0.0), -1);
        assert!(noctivue_gui_gesture_next_deadline(id).is_nan() || noctivue_gui_gesture_next_deadline(id) > 0.0);
        assert!(noctivue_gui_gesture_next_deadline(424242).is_nan());
        assert_eq!(noctivue_gui_gesture_destroy(id), 0);
        assert_eq!(noctivue_gui_gesture_is_valid(id), 0);
        assert_eq!(noctivue_gui_gesture_destroy(id), -1);
        assert_eq!(noctivue_gui_gesture_poll(id), -1);
        assert_eq!(noctivue_gui_gesture_tick(id, 1.0), -1);
    }

    #[test]
    fn gesture_drives_scroller_with_finger_tracking_and_measured_fling() {
        use crate::gui_scroll::*;
        let scroll = noctivue_gui_scroll2d_create(0, 100_000.0, 100_000.0, 100.0, 100.0);
        noctivue_gui_scroll2d_set_profile(scroll, 1); // Apple: friction 2.0 /s (decelerationRate 0.998/ms)
        let g = noctivue_gui_gesture_create(1);
        // Finger swipes UP at 1000 px/s for 320 ms; content must move DOWN the document.
        let mut t = 0.0;
        noctivue_gui_gesture_pointer(g, 1, 0, 0, 100.0, 500.0, t);
        let mut applied = 0;
        for _ in 0..20 {
            t += 16.0;
            noctivue_gui_gesture_pointer(g, 1, 1, 0, 100.0, 500.0 - 1.0 * t, t);
            applied += noctivue_gui_gesture_drive_scroll2d(g, scroll);
        }
        assert!(applied > 0);
        let dragged = noctivue_gui_scroll2d_offset_y(scroll);
        assert!((dragged - 320.0).abs() < 1e-6, "content follows the finger 1:1, got {dragged}");
        assert_eq!(noctivue_gui_scroll2d_offset_x(scroll), 0.0, "axis lock keeps x still");
        t += 4.0;
        noctivue_gui_gesture_pointer(g, 1, 2, 0, 100.0, 500.0 - 1.0 * t, t);
        noctivue_gui_gesture_drive_scroll2d(g, scroll);
        let v = noctivue_gui_scroll2d_velocity_y(scroll);
        assert!((v - 1000.0).abs() < 25.0, "release velocity from the recognizer, got {v}");
        for _ in 0..1500 {
            noctivue_gui_scroll2d_tick(scroll, 0.016);
        }
        let travelled = noctivue_gui_scroll2d_offset_y(scroll) - (320.0 + 4.0);
        // Coasting distance of an exponential decay is v / friction.
        assert!((travelled - 500.0).abs() < 20.0, "coast {travelled} px, expected ~500");
        noctivue_gui_scroll2d_destroy(scroll);
        noctivue_gui_gesture_destroy(g);
    }

    #[test]
    fn drive_passes_non_pan_gestures_through_in_order_and_rejects_bad_ids() {
        use crate::gui_scroll::*;
        let scroll = noctivue_gui_scroll2d_create(0, 1000.0, 1000.0, 100.0, 100.0);
        let g = noctivue_gui_gesture_create(0);
        noctivue_gui_gesture_pointer(g, 1, 0, 0, 5.0, 5.0, 0.0);
        noctivue_gui_gesture_pointer(g, 1, 2, 0, 5.0, 5.0, 40.0); // tap
        assert_eq!(noctivue_gui_gesture_drive_scroll2d(g, scroll), 0);
        assert_eq!(noctivue_gui_gesture_poll(g), 1, "the tap is still there");
        assert_eq!(noctivue_gui_gesture_drive_scroll2d(g, 424242), -1);
        assert_eq!(noctivue_gui_gesture_drive_scroll2d(424242, scroll), -1);
        assert_eq!(noctivue_gui_scroll2d_fling(scroll, f64::NAN, 0.0), -1);
        // A non-fling release stops momentum instead of leaving the drag estimate.
        noctivue_gui_scroll2d_fling(scroll, 0.0, 900.0);
        noctivue_gui_gesture_pointer(g, 2, 0, 0, 50.0, 50.0, 1000.0);
        noctivue_gui_gesture_pointer(g, 2, 1, 0, 50.0, 70.0, 1016.0);
        noctivue_gui_gesture_pointer(g, 2, 2, 0, 50.0, 70.0, 1200.0); // rested: no fling
        noctivue_gui_gesture_drive_scroll2d(g, scroll);
        assert_eq!(noctivue_gui_scroll2d_velocity_y(scroll), 0.0);
        noctivue_gui_scroll2d_destroy(scroll);
        noctivue_gui_gesture_destroy(g);
    }

    #[test]
    fn next_deadline_reports_long_press_and_pending_tap() {
        let mut cfg = GestureConfig::DEFAULT;
        cfg.wait_for_double_tap = true;
        let mut r = Recognizer::new(cfg);
        assert_eq!(r.next_deadline(), None);
        r.pointer(s(1, Phase::Down, 0.0, 0.0, 100.0));
        assert_eq!(r.next_deadline(), Some(600.0));
        r.pointer(s(1, Phase::Up, 0.0, 0.0, 140.0));
        assert_eq!(r.next_deadline(), Some(440.0), "delayed single tap");
        r.tick(500.0);
        assert_eq!(r.next_deadline(), None);
    }
}
