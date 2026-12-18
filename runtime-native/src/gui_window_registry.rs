//! Logical multi-window registry.
//!
//! The native callback adapters may still create platform windows directly.
//! This registry provides stable handles and lifecycle state so a windowed
//! application can own more than one logical surface without relying on HWND
//! or Winit singleton globals.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowRecord {
    pub id: i64,
    pub title: String,
    pub width: i64,
    pub height: i64,
    pub open: bool,
}

static NEXT_WINDOW_ID: AtomicI64 = AtomicI64::new(1);
static WINDOWS: OnceLock<Mutex<HashMap<i64, WindowRecord>>> = OnceLock::new();

fn windows() -> &'static Mutex<HashMap<i64, WindowRecord>> {
    WINDOWS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn create(title: String, width: i64, height: i64) -> i64 {
    let id = NEXT_WINDOW_ID.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut registry) = windows().lock() {
        registry.insert(
            id,
            WindowRecord {
                id,
                title,
                width,
                height,
                open: true,
            },
        );
    }
    id
}

pub fn get(id: i64) -> Option<WindowRecord> {
    windows()
        .lock()
        .ok()
        .and_then(|registry| registry.get(&id).cloned())
}

pub fn resize(id: i64, width: i64, height: i64) -> bool {
    if let Ok(mut registry) = windows().lock() {
        if let Some(window) = registry.get_mut(&id) {
            window.width = width;
            window.height = height;
            return true;
        }
    }
    false
}

pub fn close(id: i64) -> bool {
    if let Ok(mut registry) = windows().lock() {
        if let Some(window) = registry.get_mut(&id) {
            window.open = false;
            return true;
        }
    }
    false
}

pub fn destroy(id: i64) -> bool {
    windows()
        .lock()
        .map(|mut registry| registry.remove(&id).is_some())
        .unwrap_or(false)
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_window_create(
    title: *const u8,
    width: i64,
    height: i64,
) -> i64 {
    let title = unsafe { crate::read_str(title) }.to_string();
    if !(160..=8192).contains(&width) || !(120..=8192).contains(&height) {
        return -87;
    }
    create(title, width, height)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_window_exists(window_id: i64) -> i32 {
    get(window_id).is_some_and(|window| window.open) as i32
}

#[no_mangle]
pub extern "C" fn noctivue_gui_window_resize(window_id: i64, width: i64, height: i64) -> i32 {
    resize(window_id, width, height) as i32
}

#[no_mangle]
pub extern "C" fn noctivue_gui_window_close_id(window_id: i64) -> i32 {
    if close(window_id) {
        0
    } else {
        -1168
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_window_destroy(window_id: i64) -> i32 {
    if destroy(window_id) {
        0
    } else {
        -1168
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_distinct_window_handles() {
        let first = create("first".to_string(), 800, 600);
        let second = create("second".to_string(), 640, 480);
        assert_ne!(first, second);
        assert_eq!(get(first).unwrap().title, "first");
        assert!(resize(second, 1024, 768));
        assert_eq!(get(second).unwrap().height, 768);
        assert_eq!(noctivue_gui_window_close_id(first), 0);
        assert_eq!(noctivue_gui_window_exists(first), 0);
        assert_eq!(noctivue_gui_window_destroy(first), 0);
        assert_eq!(noctivue_gui_window_destroy(second), 0);
    }
}
