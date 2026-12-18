//! Platform-neutral accessibility node registry and native bridge hooks.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessibilityNode {
    pub window_id: i64,
    pub control_id: i32,
    pub role: i32,
    pub name: String,
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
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

pub fn clear_window(window_id: i64) {
    if let Ok(mut registry) = nodes().lock() {
        registry.retain(|(owner, _), _| *owner != window_id);
    }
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
    let name = unsafe { crate::read_str(name) }.to_string();
    set(AccessibilityNode {
        window_id,
        control_id,
        role,
        name,
        x,
        y,
        width,
        height,
    });
    0
}

#[no_mangle]
pub extern "C" fn noctivue_gui_a11y_clear_window(window_id: i64) -> i32 {
    clear_window(window_id);
    0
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
    // The registry is intentionally available on every target, but no native
    // UIA/AT-SPI/AccessibilityService provider is attached yet.
    -50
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
            role: 1,
            name: "Save".to_string(),
            x: 1,
            y: 2,
            width: 30,
            height: 10,
        });
        set(AccessibilityNode {
            window_id: 92,
            control_id: 7,
            role: 2,
            name: "Open".to_string(),
            x: 1,
            y: 2,
            width: 30,
            height: 10,
        });
        assert_eq!(get(91, 7).unwrap().name, "Save");
        assert_eq!(get(92, 7).unwrap().name, "Open");
        assert_eq!(noctivue_gui_a11y_node_count(91), 1);
        clear_window(91);
        clear_window(92);
    }
}
