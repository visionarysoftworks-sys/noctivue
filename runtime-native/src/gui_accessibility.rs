//! Platform-neutral accessibility node registry and native bridge hooks.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessibilityNode {
    pub window_id: i64,
    pub control_id: i32,
    pub parent_id: i32,
    pub role: i32,
    pub name: String,
    pub value: Option<String>,
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
    pub disabled: bool,
    pub checked: Option<bool>,
    pub selected: bool,
}

static NODES: OnceLock<Mutex<HashMap<(i64, i32), AccessibilityNode>>> = OnceLock::new();

fn nodes() -> &'static Mutex<HashMap<(i64, i32), AccessibilityNode>> {
    NODES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn set(node: AccessibilityNode) {
    if let Ok(mut registry) = nodes().lock() {
        registry.insert((node.window_id, node.control_id), node);
    }
}

pub fn get(window_id: i64, control_id: i32) -> Option<AccessibilityNode> {
    nodes()
        .lock()
        .ok()
        .and_then(|registry| registry.get(&(window_id, control_id)).cloned())
}

pub fn for_window(window_id: i64) -> Result<Vec<AccessibilityNode>, ()> {
    let registry = nodes().lock().map_err(|_| ())?;
    let mut result: Vec<_> = registry
        .values()
        .filter(|node| node.window_id == window_id)
        .cloned()
        .collect();
    result.sort_by_key(|node| node.control_id);
    Ok(result)
}

pub fn clear_window(window_id: i64) {
    if let Ok(mut registry) = nodes().lock() {
        registry.retain(|(owner, _), _| *owner != window_id);
    }
}

#[cfg(target_os = "android")]
fn notify_registry_change(window_id: i64) -> i32 {
    match crate::gui_native::notify_android_accessibility_changed(window_id) {
        Ok(()) => 0,
        Err(error) => error,
    }
}

#[cfg(not(target_os = "android"))]
fn notify_registry_change(_window_id: i64) -> i32 {
    0
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_a11y_set_node(
    window_id: i64,
    control_id: i32,
    role: i32,
    name: *const u8,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
) -> i32 {
    if window_id <= 0
        || control_id <= 0
        || width < 0
        || height < 0
        || x.checked_add(width).is_none()
        || y.checked_add(height).is_none()
    {
        return -87;
    }
    let name = unsafe { crate::read_str(name) }.to_string();
    set(AccessibilityNode {
        window_id,
        control_id,
        parent_id: 0,
        role,
        name,
        value: None,
        x,
        y,
        width,
        height,
        disabled: false,
        checked: None,
        selected: false,
    });
    notify_registry_change(window_id)
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_a11y_set_node_state(
    window_id: i64,
    control_id: i32,
    role: i32,
    name: *const u8,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    disabled: i32,
    checked: i32,
    selected: i32,
) -> i32 {
    if window_id <= 0
        || control_id <= 0
        || width < 0
        || height < 0
        || x.checked_add(width).is_none()
        || y.checked_add(height).is_none()
        || !(0..=1).contains(&disabled)
        || !(-1..=1).contains(&checked)
        || !(0..=1).contains(&selected)
    {
        return -87;
    }
    let name = unsafe { crate::read_str(name) }.to_string();
    set(AccessibilityNode {
        window_id,
        control_id,
        parent_id: 0,
        role,
        name,
        value: None,
        x,
        y,
        width,
        height,
        disabled: disabled != 0,
        checked: (checked >= 0).then_some(checked != 0),
        selected: selected != 0,
    });
    notify_registry_change(window_id)
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_a11y_set_tree_node_state(
    window_id: i64,
    control_id: i64,
    parent_id: i64,
    role: i32,
    name: *const u8,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    disabled: i32,
    checked: i32,
    selected: i32,
) -> i32 {
    let (Ok(control_id), Ok(parent_id)) = (i32::try_from(control_id), i32::try_from(parent_id))
    else {
        return -87;
    };
    if window_id <= 0
        || control_id <= 0
        || parent_id < 0
        || control_id == parent_id
        || width < 0
        || height < 0
        || x.checked_add(width).is_none()
        || y.checked_add(height).is_none()
        || !(0..=1).contains(&disabled)
        || !(-1..=1).contains(&checked)
        || !(0..=1).contains(&selected)
    {
        return -87;
    }

    let name = unsafe { crate::read_str(name) }.to_string();
    let Ok(mut registry) = nodes().lock() else {
        return -50;
    };
    if parent_id > 0 && !registry.contains_key(&(window_id, parent_id)) {
        return -1168;
    }
    registry.insert(
        (window_id, control_id),
        AccessibilityNode {
            window_id,
            control_id,
            parent_id,
            role,
            name,
            value: None,
            x,
            y,
            width,
            height,
            disabled: disabled != 0,
            checked: (checked >= 0).then_some(checked != 0),
            selected: selected != 0,
        },
    );
    drop(registry);
    notify_registry_change(window_id)
}

#[no_mangle]
pub unsafe extern "C" fn noctivue_gui_a11y_set_node_value(
    window_id: i64,
    control_id: i64,
    value: *const u8,
) -> i32 {
    let Ok(control_id) = i32::try_from(control_id) else {
        return -87;
    };
    if window_id <= 0 || control_id <= 0 {
        return -87;
    }
    let value = unsafe { crate::read_str(value) }.to_string();
    let Ok(mut registry) = nodes().lock() else {
        return -50;
    };
    let Some(node) = registry.get_mut(&(window_id, control_id)) else {
        return -1168;
    };
    node.value = Some(value);
    drop(registry);
    notify_registry_change(window_id)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_a11y_clear_window(window_id: i64) -> i32 {
    clear_window(window_id);
    notify_registry_change(window_id)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_a11y_get_role(window_id: i64, control_id: i32) -> i32 {
    get(window_id, control_id)
        .map(|node| node.role)
        .unwrap_or(-1168)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_a11y_node_count(window_id: i64) -> i64 {
    nodes()
        .lock()
        .map(|registry| {
            registry
                .keys()
                .filter(|(owner, _)| *owner == window_id)
                .count() as i64
        })
        .unwrap_or(-1)
}

#[no_mangle]
pub extern "C" fn noctivue_gui_a11y_bridge_status() -> i32 {
    #[cfg(all(feature = "a11y", any(target_os = "linux", target_os = "windows")))]
    {
        0
    }
    #[cfg(not(all(feature = "a11y", any(target_os = "linux", target_os = "windows"))))]
    {
        -50
    }
}

#[cfg(all(test, target_os = "windows"))]
mod platform_tests {
    #[test]
    fn bridge_status_matches_the_compiled_windows_provider() {
        #[cfg(feature = "a11y")]
        assert_eq!(super::noctivue_gui_a11y_bridge_status(), 0);
        #[cfg(not(feature = "a11y"))]
        assert_eq!(super::noctivue_gui_a11y_bridge_status(), -50);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accessibility_nodes_are_window_scoped() {
        clear_window(91);
        clear_window(92);
        set(AccessibilityNode {
            window_id: 91,
            control_id: 7,
            parent_id: 0,
            role: 1,
            name: "Save".to_string(),
            value: None,
            x: 1,
            y: 2,
            width: 30,
            height: 10,
            disabled: false,
            checked: None,
            selected: false,
        });
        set(AccessibilityNode {
            window_id: 92,
            control_id: 7,
            parent_id: 0,
            role: 2,
            name: "Open".to_string(),
            value: None,
            x: 1,
            y: 2,
            width: 30,
            height: 10,
            disabled: false,
            checked: None,
            selected: false,
        });
        assert_eq!(get(91, 7).unwrap().name, "Save");
        assert_eq!(get(92, 7).unwrap().name, "Open");
        assert_eq!(noctivue_gui_a11y_node_count(91), 1);
        clear_window(91);
        clear_window(92);
    }

    #[test]
    fn window_node_listing_is_stable_and_validates_geometry() {
        clear_window(93);
        set(AccessibilityNode {
            window_id: 93,
            control_id: 8,
            parent_id: 0,
            role: 1,
            name: "Second".to_string(),
            value: None,
            x: 0,
            y: 0,
            width: 10,
            height: 10,
            disabled: false,
            checked: None,
            selected: false,
        });
        set(AccessibilityNode {
            window_id: 93,
            control_id: 3,
            parent_id: 0,
            role: 1,
            name: "First".to_string(),
            value: None,
            x: 0,
            y: 0,
            width: 10,
            height: 10,
            disabled: false,
            checked: None,
            selected: false,
        });
        let nodes = for_window(93).unwrap();
        assert_eq!(
            nodes.iter().map(|node| node.control_id).collect::<Vec<_>>(),
            [3, 8]
        );
        clear_window(93);
        assert_eq!(
            unsafe { noctivue_gui_a11y_set_node(93, 1, 1, std::ptr::null(), i64::MAX, 0, 1, 1,) },
            -87
        );
    }

    #[test]
    fn stateful_nodes_preserve_accessibility_states_and_reject_invalid_values() {
        clear_window(94);
        let name_bytes = b"Save";
        let name =
            unsafe { crate::noctivue_rt_str_from_parts(name_bytes.as_ptr(), name_bytes.len()) };
        assert_eq!(
            unsafe { noctivue_gui_a11y_set_node_state(94, 5, 4, name, 1, 2, 30, 10, 1, 0, 1,) },
            0
        );
        assert_eq!(
            get(94, 5),
            Some(AccessibilityNode {
                window_id: 94,
                control_id: 5,
                parent_id: 0,
                role: 4,
                name: "Save".to_string(),
                value: None,
                x: 1,
                y: 2,
                width: 30,
                height: 10,
                disabled: true,
                checked: Some(false),
                selected: true,
            })
        );
        assert_eq!(
            unsafe { noctivue_gui_a11y_set_node_state(94, 5, 4, name, 1, 2, 30, 10, 0, 2, 0,) },
            -87
        );
        clear_window(94);
    }

    #[test]
    fn tree_nodes_require_an_existing_parent_and_keep_hierarchy() {
        clear_window(95);
        let name_bytes = b"Child";
        let name =
            unsafe { crate::noctivue_rt_str_from_parts(name_bytes.as_ptr(), name_bytes.len()) };
        assert_eq!(
            unsafe {
                noctivue_gui_a11y_set_tree_node_state(95, 2, 1, 4, name, 0, 0, 10, 10, 0, -1, 0)
            },
            -1168
        );
        assert_eq!(
            unsafe {
                noctivue_gui_a11y_set_tree_node_state(95, 1, 0, 0, name, 0, 0, 20, 20, 0, -1, 0)
            },
            0
        );
        assert_eq!(
            unsafe {
                noctivue_gui_a11y_set_tree_node_state(95, 2, 1, 4, name, 0, 0, 10, 10, 0, -1, 0)
            },
            0
        );
        assert_eq!(get(95, 2).unwrap().parent_id, 1);
        clear_window(95);
    }

    #[test]
    fn accessible_values_are_window_scoped_and_require_an_existing_node() {
        clear_window(96);
        let name_bytes = b"Query";
        let name =
            unsafe { crate::noctivue_rt_str_from_parts(name_bytes.as_ptr(), name_bytes.len()) };
        assert_eq!(
            unsafe { noctivue_gui_a11y_set_node_state(96, 7, 3, name, 0, 0, 10, 10, 0, -1, 0) },
            0
        );
        let value_bytes = b"hello";
        let value =
            unsafe { crate::noctivue_rt_str_from_parts(value_bytes.as_ptr(), value_bytes.len()) };
        assert_eq!(unsafe { noctivue_gui_a11y_set_node_value(96, 7, value) }, 0);
        assert_eq!(get(96, 7).unwrap().value.as_deref(), Some("hello"));
        assert_eq!(
            unsafe { noctivue_gui_a11y_set_node_value(96, 8, value) },
            -1168
        );
        clear_window(96);
    }
}
