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
const ERROR_INVALID_PARAMETER: i32 = 87;
const ERROR_INVALID_STATE: i32 = 5023;
const ERROR_NOT_FOUND: i32 = 1168;
fn windows() -> &'static Mutex<HashMap<i64, WindowRecord>> {
    WINDOWS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn open_native_window(window: &WindowRecord) -> Result<(), i32> {
    #[cfg(windows)]
    {
        let status = unsafe {
            crate::gui_windows::open_window_for_id(
                window.id,
                &window.title,
                window.width,
                window.height,
            )
        };
        if status != 0 {
            return Err(status);
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        crate::gui_native::open_window_for_id(window.id, &window.title, window.width, window.height)
    }
}

fn select_native_window(window_id: i64) -> Result<bool, i32> {
    #[cfg(windows)]
    {
        return crate::gui_windows::select_window_for_id(window_id);
    }
    #[cfg(not(windows))]
    {
        crate::gui_native::select_window_for_id(window_id)
    }
}

fn resize_native_window(window_id: i64, width: i64, height: i64) -> Result<(), i32> {
    #[cfg(windows)]
    {
        if crate::gui_windows::resize_window_for_id(window_id, width, height)? {
            return Ok(());
        }
    }
    #[cfg(not(windows))]
    {
        let _ = crate::gui_native::resize_window_for_id(window_id, width, height)?;
    }
    Ok(())
}

fn close_native_window(window_id: i64) -> Result<(), i32> {
    #[cfg(windows)]
    {
        crate::gui_windows::close_window_for_id(window_id)?;
    }
    #[cfg(not(windows))]
    {
        let _ = crate::gui_native::close_window_for_id(window_id)?;
    }
    Ok(())
}

fn destroy_native_window(window_id: i64) -> Result<(), i32> {
    #[cfg(windows)]
    {
        crate::gui_windows::destroy_window_for_id(window_id)?;
    }
    #[cfg(not(windows))]
    {
        let _ = crate::gui_native::destroy_window_for_id(window_id)?;
    }
    Ok(())
}

pub fn create(title: String, width: i64, height: i64) -> Result<i64, i32> {
    if title.is_empty() || !(160..=8192).contains(&width) || !(120..=8192).contains(&height) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let id = NEXT_WINDOW_ID
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .map_err(|_| ERROR_INVALID_STATE)?;
    let mut registry = windows().lock().map_err(|_| ERROR_INVALID_STATE)?;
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
    Ok(id)
}

pub fn get(id: i64) -> Option<WindowRecord> {
    windows()
        .lock()
        .ok()
        .and_then(|registry| registry.get(&id).cloned())
}

pub fn resize(id: i64, width: i64, height: i64) -> bool {
    resize_checked(id, width, height).is_ok()
}

fn resize_checked(id: i64, width: i64, height: i64) -> Result<(), i32> {
    if !(160..=8192).contains(&width) || !(120..=8192).contains(&height) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let mut registry = windows().lock().map_err(|_| ERROR_INVALID_STATE)?;
    let window = registry.get_mut(&id).ok_or(ERROR_NOT_FOUND)?;
    if !window.open {
        return Err(ERROR_NOT_FOUND);
    }
    window.width = width;
    window.height = height;
    Ok(())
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
    let id = match create(title, width, height) {
        Ok(id) => id,
        Err(error) => return -i64::from(error),
    };
    let Some(window) = get(id) else {
        destroy(id);
        return -i64::from(ERROR_INVALID_STATE);
    };
    if let Err(error) = open_native_window(&window) {
        destroy(id);
        return -i64::from(error);
    }
    id
}

#[no_mangle]
pub extern "C" fn noctivue_gui_window_exists(window_id: i64) -> i32 {
    get(window_id).is_some_and(|window| window.open) as i32
}

#[no_mangle]
pub extern "C" fn noctivue_gui_window_resize(window_id: i64, width: i64, height: i64) -> i32 {
    if !get(window_id).is_some_and(|window| window.open) {
        return -ERROR_NOT_FOUND;
    }
    if let Err(error) = resize_native_window(window_id, width, height) {
        return -error;
    }
    resize_checked(window_id, width, height).map_or_else(|error| -error, |_| 0)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_window_close_id(window_id: i64) -> i32 {
    if get(window_id).is_none() {
        return -ERROR_NOT_FOUND;
    }
    if let Err(error) = close_native_window(window_id) {
        return -error;
    }
    if close(window_id) {
        0
    } else {
        -ERROR_NOT_FOUND
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_window_destroy(window_id: i64) -> i32 {
    if get(window_id).is_none() {
        return -ERROR_NOT_FOUND;
    }
    if let Err(error) = destroy_native_window(window_id) {
        return -error;
    }
    if destroy(window_id) {
        0
    } else {
        -ERROR_NOT_FOUND
    }
}

#[no_mangle]
pub extern "C" fn noctivue_gui_window_select(window_id: i64) -> i32 {
    if get(window_id).is_none() {
        return -ERROR_NOT_FOUND;
    }
    match select_native_window(window_id) {
        Ok(true) => 0,
        Ok(false) => -ERROR_NOT_FOUND,
        Err(error) => -error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_distinct_window_handles() {
        let first = create("first".to_string(), 800, 600).unwrap();
        let second = create("second".to_string(), 640, 480).unwrap();
        assert_ne!(first, second);
        assert_eq!(get(first).unwrap().title, "first");
        assert!(resize(second, 1024, 768));
        assert_eq!(get(second).unwrap().height, 768);
        assert_eq!(noctivue_gui_window_close_id(first), 0);
        assert_eq!(noctivue_gui_window_exists(first), 0);
        assert_eq!(noctivue_gui_window_destroy(first), 0);
        assert_eq!(noctivue_gui_window_destroy(second), 0);
    }

    #[test]
    fn resize_status_uses_zero_for_success_and_preserves_errors() {
        let window = create("resize".to_string(), 800, 600).unwrap();

        assert_eq!(noctivue_gui_window_resize(window, 1024, 768), 0);
        assert_eq!(get(window).unwrap().width, 1024);
        assert_eq!(
            noctivue_gui_window_resize(window, 100, 768),
            -ERROR_INVALID_PARAMETER
        );
        assert_eq!(
            noctivue_gui_window_resize(i64::MAX, 1024, 768),
            -ERROR_NOT_FOUND
        );
        assert_eq!(noctivue_gui_window_close_id(window), 0);
        assert_eq!(
            noctivue_gui_window_resize(window, 1280, 720),
            -ERROR_NOT_FOUND
        );

        assert_eq!(noctivue_gui_window_destroy(window), 0);
    }

    #[test]
    fn create_rejects_invalid_title_and_dimensions() {
        assert_eq!(
            create(String::new(), 800, 600),
            Err(ERROR_INVALID_PARAMETER)
        );
        assert_eq!(
            create("small".to_string(), 100, 600),
            Err(ERROR_INVALID_PARAMETER)
        );
        assert_eq!(
            create("large".to_string(), 800, 9000),
            Err(ERROR_INVALID_PARAMETER)
        );
    }
}
