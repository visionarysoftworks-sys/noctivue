//! Platform-neutral float offsets applied only at native render submission.
//!
//! Layout coordinates remain integer; this state translates draw commands
//! without changing or accumulating layout values.

use std::sync::Mutex;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Default)]
pub struct RenderOffset {
    pub x: f64,
    pub y: f64,
}

static RENDER_OFFSET: OnceLock<Mutex<RenderOffset>> = OnceLock::new();

fn offset_state() -> &'static Mutex<RenderOffset> {
    RENDER_OFFSET.get_or_init(|| Mutex::new(RenderOffset::default()))
}

pub fn current() -> RenderOffset {
    offset_state()
        .lock()
        .map(|offset| *offset)
        .unwrap_or_default()
}

pub fn translate_point(x: i64, y: i64) -> (f64, f64) {
    let offset = current();
    (x as f64 + offset.x, y as f64 + offset.y)
}

pub fn translate_rect(x: i64, y: i64, width: i64, height: i64) -> (f64, f64, f64, f64) {
    let offset = current();
    (
        x as f64 + offset.x,
        y as f64 + offset.y,
        width as f64,
        height as f64,
    )
}

fn notify_render_offset_changed() {
    #[cfg(windows)]
    crate::gui_windows::render_offset_changed();
    #[cfg(any(target_os = "android", target_os = "linux", target_os = "macos"))]
    crate::gui_native::render_offset_changed();
}

#[no_mangle]
pub extern "C" fn noctivue_gui_render_set_offset(x: f64, y: f64) -> i32 {
    if !x.is_finite() || !y.is_finite() {
        return -1;
    }
    let updated = match offset_state().lock() {
        Ok(mut offset) => {
            *offset = RenderOffset { x, y };
            true
        }
        Err(_) => false,
    };
    if updated {
        notify_render_offset_changed();
        0
    } else {
        -1
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_render_get_offset_x() -> f64 {
    current().x
}

#[no_mangle]
pub extern "C" fn noctivue_gui_render_get_offset_y() -> f64 {
    current().y
}

#[no_mangle]
pub extern "C" fn noctivue_gui_render_clear_offset() -> i32 {
    noctivue_gui_render_set_offset(0.0, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_translates_render_only() {
        assert_eq!(noctivue_gui_render_set_offset(2.25, -1.5), 0);
        assert_eq!(noctivue_gui_render_get_offset_x(), 2.25);
        assert_eq!(noctivue_gui_render_get_offset_y(), -1.5);
        assert_eq!(translate_point(10, 20), (12.25, 18.5));
        assert_eq!(translate_rect(3, 4, 30, 40), (5.25, 2.5, 30.0, 40.0));
        assert_eq!(noctivue_gui_render_clear_offset(), 0);
        assert_eq!(current().x, 0.0);
        assert_eq!(current().y, 0.0);
    }

    #[test]
    fn offset_rejects_non_finite_values() {
        assert_eq!(noctivue_gui_render_set_offset(f64::NAN, 0.0), -1);
        assert_eq!(noctivue_gui_render_set_offset(0.0, f64::INFINITY), -1);
    }
}
