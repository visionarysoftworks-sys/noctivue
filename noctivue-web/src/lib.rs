//! Noctivue engine core for the browser.
//!
//! Shares the engine's platform-independent modules with the native crate
//! (source-included, not copied) and exposes them through a plain C ABI that
//! the JS loader in `web/noctivue_web.js` calls. Drawing is done by the
//! CanvasKit (Skia-on-WASM) renderer in `web/`; this module covers everything
//! that needs no GPU: widget tree → HTML/ARIA/CSS, accessibility audit,
//! DOM-event translation, contrast math, animation curves and scroll physics.
//!
//! Strings cross the boundary as UTF-8 in linear memory: JS allocates with
//! `nv_alloc`, passes `(ptr, len)`, and reads results from the output buffer
//! (`nv_out_ptr` / `nv_out_len`).

#![allow(clippy::missing_safety_doc)]

#[path = "../../runtime-native/src/gui_a11y.rs"]
pub mod gui_a11y;
#[path = "../../runtime-native/src/gui_animation.rs"]
pub mod gui_animation;
#[path = "../../runtime-native/src/gui_gesture.rs"]
pub mod gui_gesture;
#[path = "../../runtime-native/src/gui_scroll.rs"]
pub mod gui_scroll;
#[path = "../../runtime-native/src/gui_web.rs"]
pub mod gui_web;

use gui_a11y::{A11yIssue, A11yTree};
use gui_web::{AccessibilityRole, DesignTokens, DomEvent, WidgetKind, WidgetNode};
use serde::Deserialize;
use std::cell::RefCell;

thread_local! {
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn set_out(text: String) {
    OUT.with(|out| *out.borrow_mut() = text.into_bytes());
}

#[no_mangle]
pub extern "C" fn nv_alloc(len: usize) -> *mut u8 {
    let mut buffer = Vec::<u8>::with_capacity(len.max(1));
    let ptr = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    ptr
}

#[no_mangle]
pub unsafe extern "C" fn nv_dealloc(ptr: *mut u8, len: usize) {
    drop(Vec::from_raw_parts(ptr, 0, len.max(1)));
}

#[no_mangle]
pub extern "C" fn nv_out_ptr() -> *const u8 {
    OUT.with(|out| out.borrow().as_ptr())
}

#[no_mangle]
pub extern "C" fn nv_out_len() -> usize {
    OUT.with(|out| out.borrow().len())
}

unsafe fn input<'a>(ptr: *const u8, len: usize) -> &'a str {
    std::str::from_utf8(std::slice::from_raw_parts(ptr, len)).unwrap_or("")
}

// ---- JSON widget tree ------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(default)]
struct JsonNode {
    kind: String,
    id: Option<i32>,
    text: String,
    label: Option<String>,
    role: Option<String>,
    heading_level: Option<u8>,
    value: Option<String>,
    checked: bool,
    selected: bool,
    disabled: bool,
    src: Option<String>,
    style: Vec<(String, String)>,
    children: Vec<JsonNode>,
}

fn kind(name: &str) -> Option<WidgetKind> {
    use WidgetKind::*;
    Some(match name {
        "label" => Label,
        "button" => Button,
        "text_field" => TextField,
        "text_area" => TextArea,
        "password_field" => PasswordField,
        "check_box" => CheckBox,
        "radio_button" => RadioButton,
        "switch" => Switch,
        "slider" => Slider,
        "select" => Select,
        "heading" => Heading,
        "paragraph" => Paragraph,
        "image" => Image,
        "container" => Container,
        "row" => Row,
        "column" => Column,
        "scroll_view" => ScrollView,
        "dialog" => Dialog,
        "list" => List,
        "list_item" => ListItem,
        "data_table" => DataTable,
        "tabs" => Tabs,
        "tab" => Tab,
        _ => return None,
    })
}

fn role(name: &str) -> Option<AccessibilityRole> {
    use AccessibilityRole::*;
    [
        PushButton, Link, CheckBox, RadioButton, Switch, Slider, ComboBox, List, ListItem, Table, Tab, MenuItem,
        Dialog, Alert, ProgressIndicator, Image,
    ]
    .into_iter()
    .find(|candidate| candidate.aria() == name)
}

fn convert(node: JsonNode) -> Result<WidgetNode, i32> {
    let mut out = WidgetNode::new(kind(&node.kind).ok_or(-2)?);
    out.id = node.id;
    out.text = node.text;
    out.label = node.label;
    out.role = match node.role {
        Some(name) => Some(role(&name).ok_or(-3)?),
        None => None,
    };
    if let Some(level) = node.heading_level {
        out.heading_level = level;
    }
    out.value = node.value;
    out.checked = node.checked;
    out.selected = node.selected;
    out.disabled = node.disabled;
    out.src = node.src;
    out.style = node.style;
    out.children = node.children.into_iter().map(convert).collect::<Result<_, _>>()?;
    Ok(out)
}

fn parse(json: &str) -> Result<WidgetNode, i32> {
    convert(serde_json::from_str::<JsonNode>(json).map_err(|_| -1)?)
}

/// Render a JSON widget tree to HTML into the output buffer.
/// Returns 0, `-1` invalid JSON, `-2` unknown widget kind, `-3` unknown role.
#[no_mangle]
pub unsafe extern "C" fn nv_render_html(ptr: *const u8, len: usize) -> i32 {
    match parse(input(ptr, len)) {
        Ok(tree) => {
            set_out(gui_web::render_html(&tree));
            0
        }
        Err(code) => code,
    }
}

/// Full HTML document (design-token CSS included); `title_ptr` is the title.
#[no_mangle]
pub unsafe extern "C" fn nv_render_document(
    ptr: *const u8,
    len: usize,
    title_ptr: *const u8,
    title_len: usize,
) -> i32 {
    match parse(input(ptr, len)) {
        Ok(tree) => {
            set_out(gui_web::render_document(input(title_ptr, title_len), &tree, &DesignTokens::default()));
            0
        }
        Err(code) => code,
    }
}

/// Accessibility audit of a JSON widget tree. Output: JSON array of
/// `{"issue": "...", "id": n}`.
#[no_mangle]
pub unsafe extern "C" fn nv_a11y_audit(ptr: *const u8, len: usize) -> i32 {
    match parse(input(ptr, len)) {
        Ok(tree) => {
            let issues: Vec<String> = A11yTree::from_widgets(&tree, "page")
                .audit()
                .iter()
                .map(|issue| match issue {
                    A11yIssue::MissingName { id } => format!("{{\"issue\":\"missing_name\",\"id\":{id}}}"),
                    A11yIssue::DuplicateId { id } => format!("{{\"issue\":\"duplicate_id\",\"id\":{id}}}"),
                    A11yIssue::HeadingSkip { id, from, to } => {
                        format!("{{\"issue\":\"heading_skip\",\"id\":{id},\"from\":{from},\"to\":{to}}}")
                    }
                })
                .collect();
            set_out(format!("[{}]", issues.join(",")));
            0
        }
        Err(code) => code,
    }
}

/// Translate a DOM event. Output: `[kind, v0, v1, v2]` JSON, or `[]` when the
/// event has no native equivalent. `control_id < 0` means "no control".
#[no_mangle]
pub unsafe extern "C" fn nv_translate_event(
    kind_ptr: *const u8,
    kind_len: usize,
    control_id: i32,
    x: i32,
    y: i32,
    button: i32,
    key_code: i32,
    wheel_delta: i32,
) -> i32 {
    let event = DomEvent {
        kind: input(kind_ptr, kind_len).to_owned(),
        control_id: (control_id >= 0).then_some(control_id),
        x,
        y,
        button,
        key_code,
        wheel_delta,
    };
    match gui_web::translate_dom_event(&event) {
        Some((code, [a, b, c])) => set_out(format!("[{code},{a},{b},{c}]")),
        None => set_out("[]".to_owned()),
    }
    0
}

#[no_mangle]
pub extern "C" fn nv_contrast_ratio(r1: u8, g1: u8, b1: u8, r2: u8, g2: u8, b2: u8) -> f64 {
    gui_a11y::contrast_ratio((r1, g1, b1), (r2, g2, b2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_tree_renders_and_reports_errors() {
        let tree = r#"{"kind":"column","children":[{"kind":"button","text":"Hi <b>","id":3}]}"#;
        let node = parse(tree).unwrap();
        let html = gui_web::render_html(&node);
        assert!(html.contains("&lt;b&gt;") && html.contains("data-nv-id=\"3\""));
        assert_eq!(parse("{").err(), Some(-1));
        assert_eq!(parse(r#"{"kind":"marquee"}"#).err(), Some(-2));
        assert_eq!(parse(r#"{"kind":"label","role":"nope"}"#).err(), Some(-3));
    }
}
