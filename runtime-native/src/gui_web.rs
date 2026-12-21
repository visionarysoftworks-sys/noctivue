//! Web DOM target (UI engine plan section 6).
//!
//! Translates the platform-neutral widget tree into semantic HTML, generates
//! CSS custom properties from design tokens, maps accessibility roles to ARIA
//! and translates DOM events into Noctivue GUI event codes. Pure Rust with no
//! platform dependencies, so it runs inside WASM or natively (tests, SSR).
//!
//! All text and attribute values are HTML-escaped; `src`/`href` values are
//! restricted to safe URL schemes and inline styles are filtered, so a widget
//! tree built from untrusted strings cannot inject markup or script.

use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidgetKind {
    Label,
    Button,
    TextField,
    TextArea,
    PasswordField,
    CheckBox,
    RadioButton,
    Switch,
    Slider,
    Select,
    Heading,
    Paragraph,
    Image,
    Container,
    Row,
    Column,
    ScrollView,
    Dialog,
    List,
    ListItem,
    DataTable,
    Tabs,
    Tab,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessibilityRole {
    PushButton,
    Link,
    CheckBox,
    RadioButton,
    Switch,
    Slider,
    ComboBox,
    List,
    ListItem,
    Table,
    Tab,
    MenuItem,
    Dialog,
    Alert,
    ProgressIndicator,
    Image,
}

impl AccessibilityRole {
    pub fn aria(self) -> &'static str {
        match self {
            Self::PushButton => "button",
            Self::Link => "link",
            Self::CheckBox => "checkbox",
            Self::RadioButton => "radio",
            Self::Switch => "switch",
            Self::Slider => "slider",
            Self::ComboBox => "combobox",
            Self::List => "list",
            Self::ListItem => "listitem",
            Self::Table => "table",
            Self::Tab => "tab",
            Self::MenuItem => "menuitem",
            Self::Dialog => "dialog",
            Self::Alert => "alert",
            Self::ProgressIndicator => "progressbar",
            Self::Image => "img",
        }
    }
}

#[derive(Clone, Debug)]
pub struct WidgetNode {
    pub kind: WidgetKind,
    /// Stable control id; emitted as `data-nv-id` and used by event translation.
    pub id: Option<i32>,
    pub text: String,
    /// Accessible name (`aria-label`).
    pub label: Option<String>,
    pub role: Option<AccessibilityRole>,
    /// Heading level 1..=6 (default 2).
    pub heading_level: u8,
    pub value: Option<String>,
    pub checked: bool,
    pub selected: bool,
    pub disabled: bool,
    /// Image source.
    pub src: Option<String>,
    /// Extra inline style declarations (`property`, `value`), sanitized.
    pub style: Vec<(String, String)>,
    pub children: Vec<WidgetNode>,
}

impl WidgetNode {
    pub fn new(kind: WidgetKind) -> Self {
        Self {
            kind,
            id: None,
            text: String::new(),
            label: None,
            role: None,
            heading_level: 2,
            value: None,
            checked: false,
            selected: false,
            disabled: false,
            src: None,
            style: Vec::new(),
            children: Vec::new(),
        }
    }

    pub fn text(kind: WidgetKind, text: &str) -> Self {
        let mut node = Self::new(kind);
        node.text = text.to_owned();
        node
    }

    pub fn with_children(mut self, children: Vec<WidgetNode>) -> Self {
        self.children = children;
        self
    }
}

/// Escape text for HTML element content and quoted attribute values.
pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Allow relative URLs plus `http`, `https` and raster `data:image/` URLs.
fn safe_url(url: &str) -> bool {
    let trimmed: String = url
        .chars()
        .filter(|c| !c.is_control() && !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    if let Some(colon) = trimmed.find(':') {
        let scheme_end = trimmed.find(['/', '?', '#']).unwrap_or(usize::MAX);
        if colon < scheme_end {
            return trimmed.starts_with("http:")
                || trimmed.starts_with("https:")
                || (trimmed.starts_with("data:image/") && !trimmed.starts_with("data:image/svg"));
        }
    }
    true
}

fn safe_style_entry(property: &str, value: &str) -> bool {
    !property.is_empty()
        && property.chars().all(|c| c.is_ascii_lowercase() || c == '-')
        && !value.is_empty()
        && !value.chars().any(|c| matches!(c, ';' | '{' | '}' | '<' | '>' | '"' | '\\' | '\n' | '\r'))
        && !value.to_ascii_lowercase().contains("url(")
        && !value.to_ascii_lowercase().contains("expression(")
}

fn push_attr(out: &mut String, name: &str, value: &str) {
    let _ = write!(out, " {name}=\"{}\"", escape_html(value));
}

fn push_common(out: &mut String, node: &WidgetNode, base_style: &str) {
    if let Some(id) = node.id {
        let _ = write!(out, " data-nv-id=\"{id}\"");
    }
    if let Some(role) = node.role {
        push_attr(out, "role", role.aria());
    }
    if let Some(label) = &node.label {
        push_attr(out, "aria-label", label);
    }
    if node.disabled {
        out.push_str(" disabled aria-disabled=\"true\"");
    }
    let mut style = String::from(base_style);
    for (property, value) in &node.style {
        if safe_style_entry(property, value) {
            let _ = write!(style, "{property}:{value};");
        }
    }
    if !style.is_empty() {
        push_attr(out, "style", &style);
    }
}

/// Render a widget tree to semantic HTML (no surrounding document).
pub fn render_html(root: &WidgetNode) -> String {
    let mut out = String::new();
    render_node(root, &mut out, false);
    out
}

fn render_children(node: &WidgetNode, out: &mut String, in_table: bool) {
    for child in &node.children {
        render_node(child, out, in_table);
    }
}

fn render_node(node: &WidgetNode, out: &mut String, in_table: bool) {
    use WidgetKind::*;
    let text = escape_html(&node.text);
    match node.kind {
        Label => {
            out.push_str("<span");
            push_common(out, node, "");
            let _ = write!(out, ">{text}");
            render_children(node, out, false);
            out.push_str("</span>");
        }
        Button => {
            out.push_str("<button type=\"button\"");
            push_common(out, node, "");
            let _ = write!(out, ">{text}");
            render_children(node, out, false);
            out.push_str("</button>");
        }
        Tab => {
            out.push_str("<button type=\"button\"");
            if node.role.is_none() {
                out.push_str(" role=\"tab\"");
            }
            push_common(out, node, "");
            let _ = write!(out, " aria-selected=\"{}\">{text}", node.selected);
            render_children(node, out, false);
            out.push_str("</button>");
        }
        Switch => {
            out.push_str("<button type=\"button\"");
            if node.role.is_none() {
                out.push_str(" role=\"switch\"");
            }
            push_common(out, node, "");
            let _ = write!(out, " aria-checked=\"{}\">{text}</button>", node.checked);
        }
        TextField | PasswordField | CheckBox | RadioButton | Slider => {
            let kind = match node.kind {
                TextField => "text",
                PasswordField => "password",
                CheckBox => "checkbox",
                RadioButton => "radio",
                _ => "range",
            };
            let _ = write!(out, "<input type=\"{kind}\"");
            push_common(out, node, "");
            if let Some(value) = &node.value {
                push_attr(out, "value", value);
            }
            if node.checked {
                out.push_str(" checked");
            }
            out.push_str(">");
        }
        TextArea => {
            out.push_str("<textarea");
            push_common(out, node, "");
            let value = node.value.as_deref().unwrap_or(&node.text);
            let _ = write!(out, ">{}</textarea>", escape_html(value));
        }
        Select => {
            out.push_str("<select");
            push_common(out, node, "");
            out.push('>');
            for child in &node.children {
                let _ = write!(
                    out,
                    "<option{}{}>{}</option>",
                    child
                        .value
                        .as_ref()
                        .map(|v| format!(" value=\"{}\"", escape_html(v)))
                        .unwrap_or_default(),
                    if child.selected { " selected" } else { "" },
                    escape_html(&child.text)
                );
            }
            out.push_str("</select>");
        }
        Heading => {
            let level = node.heading_level.clamp(1, 6);
            let _ = write!(out, "<h{level}");
            push_common(out, node, "");
            let _ = write!(out, ">{text}");
            render_children(node, out, false);
            let _ = write!(out, "</h{level}>");
        }
        Paragraph => {
            out.push_str("<p");
            push_common(out, node, "");
            let _ = write!(out, ">{text}");
            render_children(node, out, false);
            out.push_str("</p>");
        }
        Image => {
            out.push_str("<img");
            push_common(out, node, "");
            if let Some(src) = node.src.as_deref().filter(|src| safe_url(src)) {
                push_attr(out, "src", src);
            }
            // Images always carry alt text: the accessible name, else empty
            // (decorative).
            push_attr(out, "alt", node.label.as_deref().unwrap_or(&node.text));
            out.push('>');
        }
        Container | Column => {
            out.push_str("<div");
            push_common(out, node, "display:flex;flex-direction:column;");
            out.push('>');
            out.push_str(&text);
            render_children(node, out, false);
            out.push_str("</div>");
        }
        Row if in_table => {
            out.push_str("<tr");
            push_common(out, node, "");
            out.push('>');
            for cell in &node.children {
                out.push_str("<td>");
                render_node(cell, out, false);
                out.push_str("</td>");
            }
            out.push_str("</tr>");
        }
        Row => {
            out.push_str("<div");
            push_common(out, node, "display:flex;flex-direction:row;");
            out.push('>');
            out.push_str(&text);
            render_children(node, out, false);
            out.push_str("</div>");
        }
        ScrollView => {
            out.push_str("<div");
            push_common(out, node, "overflow:auto;");
            out.push('>');
            render_children(node, out, false);
            out.push_str("</div>");
        }
        Dialog => {
            out.push_str("<dialog open");
            push_common(out, node, "");
            out.push('>');
            out.push_str(&text);
            render_children(node, out, false);
            out.push_str("</dialog>");
        }
        List => {
            out.push_str("<ul");
            push_common(out, node, "");
            out.push('>');
            render_children(node, out, false);
            out.push_str("</ul>");
        }
        ListItem => {
            out.push_str("<li");
            push_common(out, node, "");
            let _ = write!(out, ">{text}");
            render_children(node, out, false);
            out.push_str("</li>");
        }
        DataTable => {
            out.push_str("<table");
            push_common(out, node, "");
            out.push_str("><tbody>");
            render_children(node, out, true);
            out.push_str("</tbody></table>");
        }
        Tabs => {
            out.push_str("<div role=\"tablist\"");
            push_common(out, node, "");
            out.push('>');
            render_children(node, out, false);
            out.push_str("</div>");
        }
    }
}

/// Design tokens, mirroring `stdlib/gui/design.nv`.
#[derive(Clone, Debug)]
pub struct DesignTokens {
    pub background: (u8, u8, u8),
    pub surface: (u8, u8, u8),
    pub foreground: (u8, u8, u8),
    pub accent: (u8, u8, u8),
    pub border: (u8, u8, u8),
    /// Spacing scale in px: xs, sm, md, lg, xl.
    pub spacing: [u32; 5],
}

impl Default for DesignTokens {
    fn default() -> Self {
        Self {
            background: (250, 250, 252),
            surface: (255, 255, 255),
            foreground: (32, 34, 38),
            accent: (40, 110, 220),
            border: (190, 192, 198),
            spacing: [4, 8, 16, 24, 32],
        }
    }
}

/// CSS custom properties for `tokens` on `:root`.
pub fn tokens_css(tokens: &DesignTokens) -> String {
    let rgb = |c: (u8, u8, u8)| format!("rgb({}, {}, {})", c.0, c.1, c.2);
    let mut css = String::from(":root {\n");
    for (name, color) in [
        ("background", tokens.background),
        ("surface", tokens.surface),
        ("foreground", tokens.foreground),
        ("accent", tokens.accent),
        ("border", tokens.border),
    ] {
        let _ = writeln!(css, "  --nv-{name}: {};", rgb(color));
    }
    for (name, px) in ["xs", "sm", "md", "lg", "xl"].iter().zip(tokens.spacing) {
        let _ = writeln!(css, "  --nv-spacing-{name}: {px}px;");
    }
    css.push_str("}\n");
    css
}

/// A complete HTML document for `root` with token CSS and base styles.
pub fn render_document(title: &str, root: &WidgetNode, tokens: &DesignTokens) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n<style>\n{}\
body {{ margin: 0; background: var(--nv-background); color: var(--nv-foreground); \
font-family: system-ui, sans-serif; }}\nbutton, input, select, textarea {{ font: inherit; }}\n\
button[role=\"tab\"][aria-selected=\"true\"] {{ border-bottom: 2px solid var(--nv-accent); }}\n</style>\n</head>\n<body>\n{}\n</body>\n</html>\n",
        escape_html(title),
        tokens_css(tokens),
        render_html(root)
    )
}

// ----- DOM event translation ---------------------------------------------

/// Event codes shared with the native GUI ABI (`noctivue_gui_poll_event`).
pub const EVENT_CONTROL_ACTIVATED: i32 = 5;
pub const EVENT_CONTROL_CHANGED: i32 = 6;
pub const EVENT_KEY_DOWN: i32 = 10;
pub const EVENT_KEY_UP: i32 = 12;
pub const EVENT_TEXT_INPUT: i32 = 13;
pub const EVENT_POINTER_MOVED: i32 = 20;
pub const EVENT_POINTER_DOWN: i32 = 21;
pub const EVENT_POINTER_UP: i32 = 22;
pub const EVENT_POINTER_CANCELLED: i32 = 23;
pub const EVENT_POINTER_WHEEL: i32 = 24;

/// Raw facts about a DOM event, as gathered by the JS shim.
#[derive(Clone, Debug, Default)]
pub struct DomEvent {
    /// DOM event type, e.g. `"click"`, `"pointerdown"`.
    pub kind: String,
    /// `data-nv-id` of the target, when it has one.
    pub control_id: Option<i32>,
    pub x: i32,
    pub y: i32,
    /// `MouseEvent.button` (0 primary).
    pub button: i32,
    pub key_code: i32,
    /// `WheelEvent.deltaY`, in pixels.
    pub wheel_delta: i32,
}

/// Translated native-style event: `(kind, [v0, v1, v2])`.
pub type NativeStyleEvent = (i32, [i32; 3]);

pub fn translate_dom_event(event: &DomEvent) -> Option<NativeStyleEvent> {
    Some(match event.kind.as_str() {
        "click" => (EVENT_CONTROL_ACTIVATED, [event.control_id?, 0, 0]),
        "input" | "change" => (EVENT_CONTROL_CHANGED, [event.control_id?, 0, 0]),
        "keydown" => (EVENT_KEY_DOWN, [event.key_code, 0, 0]),
        "keyup" => (EVENT_KEY_UP, [event.key_code, 0, 0]),
        "pointermove" => (EVENT_POINTER_MOVED, [event.x, event.y, 0]),
        "pointerdown" => (EVENT_POINTER_DOWN, [event.x, event.y, event.button]),
        "pointerup" => (EVENT_POINTER_UP, [event.x, event.y, event.button]),
        "pointercancel" => (EVENT_POINTER_CANCELLED, [0, 0, 0]),
        "wheel" => (EVENT_POINTER_WHEEL, [event.x, event.y, event.wheel_delta]),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use WidgetKind::*;

    #[test]
    fn maps_widget_kinds_to_semantic_elements() {
        let cases: &[(WidgetKind, &str)] = &[
            (Label, "<span>hi</span>"),
            (Button, "<button type=\"button\">hi</button>"),
            (Paragraph, "<p>hi</p>"),
            (ListItem, "<li>hi</li>"),
        ];
        for (kind, expected) in cases {
            assert_eq!(render_html(&WidgetNode::text(*kind, "hi")), *expected);
        }
        assert!(render_html(&WidgetNode::new(TextField)).starts_with("<input type=\"text\""));
        assert!(render_html(&WidgetNode::new(PasswordField)).contains("type=\"password\""));
        assert!(render_html(&WidgetNode::new(CheckBox)).contains("type=\"checkbox\""));
        assert!(render_html(&WidgetNode::new(RadioButton)).contains("type=\"radio\""));
        assert!(render_html(&WidgetNode::new(Slider)).contains("type=\"range\""));
        assert!(render_html(&WidgetNode::new(TextArea)).starts_with("<textarea"));
        assert!(render_html(&WidgetNode::new(Dialog)).starts_with("<dialog open"));
    }

    #[test]
    fn containers_use_flexbox_and_scrollview_overflows() {
        let row = render_html(&WidgetNode::new(Row));
        assert!(row.contains("display:flex;flex-direction:row;"));
        let col = render_html(&WidgetNode::new(Column));
        assert!(col.contains("flex-direction:column"));
        assert!(render_html(&WidgetNode::new(ScrollView)).contains("overflow:auto"));
    }

    #[test]
    fn heading_levels_clamp_and_default_to_two() {
        assert_eq!(render_html(&WidgetNode::text(Heading, "T")), "<h2>T</h2>");
        let mut h = WidgetNode::text(Heading, "T");
        h.heading_level = 9;
        assert_eq!(render_html(&h), "<h6>T</h6>");
        h.heading_level = 0;
        assert_eq!(render_html(&h), "<h1>T</h1>");
    }

    #[test]
    fn switch_and_tabs_carry_aria_state() {
        let mut sw = WidgetNode::text(Switch, "Wi-Fi");
        sw.checked = true;
        let html = render_html(&sw);
        assert!(html.contains("role=\"switch\"") && html.contains("aria-checked=\"true\""));
        let mut tab = WidgetNode::text(Tab, "One");
        tab.selected = true;
        let tabs = WidgetNode::new(Tabs).with_children(vec![tab]);
        let html = render_html(&tabs);
        assert!(html.starts_with("<div role=\"tablist\">"));
        assert!(html.contains("role=\"tab\"") && html.contains("aria-selected=\"true\""));
        assert_eq!(html.matches("role=\"tab\"").count(), 1);
    }

    #[test]
    fn explicit_role_overrides_default_without_duplicates() {
        let mut tab = WidgetNode::text(Tab, "x");
        tab.role = Some(AccessibilityRole::MenuItem);
        let html = render_html(&tab);
        assert!(html.contains("role=\"menuitem\""));
        assert!(!html.contains("role=\"tab\""));
        assert_eq!(html.matches("role=").count(), 1);
    }

    #[test]
    fn select_renders_options_and_table_renders_rows() {
        let select = WidgetNode::new(Select).with_children(vec![
            { let mut o = WidgetNode::text(ListItem, "A"); o.value = Some("a".into()); o },
            { let mut o = WidgetNode::text(ListItem, "B"); o.selected = true; o },
        ]);
        assert_eq!(
            render_html(&select),
            "<select><option value=\"a\">A</option><option selected>B</option></select>"
        );
        let table = WidgetNode::new(DataTable).with_children(vec![WidgetNode::new(Row)
            .with_children(vec![WidgetNode::text(Label, "c1"), WidgetNode::text(Label, "c2")])]);
        assert_eq!(
            render_html(&table),
            "<table><tbody><tr><td><span>c1</span></td><td><span>c2</span></td></tr></tbody></table>"
        );
    }

    #[test]
    fn accessibility_roles_map_to_aria() {
        use AccessibilityRole::*;
        let expected = [
            (PushButton, "button"), (Link, "link"), (CheckBox, "checkbox"), (RadioButton, "radio"),
            (Switch, "switch"), (Slider, "slider"), (ComboBox, "combobox"), (List, "list"),
            (ListItem, "listitem"), (Table, "table"), (Tab, "tab"), (MenuItem, "menuitem"),
            (Dialog, "dialog"), (Alert, "alert"), (ProgressIndicator, "progressbar"), (Image, "img"),
        ];
        for (role, aria) in expected {
            assert_eq!(role.aria(), aria);
        }
        let mut node = WidgetNode::text(Label, "x");
        node.role = Some(Alert);
        node.label = Some("Heads up".into());
        let html = render_html(&node);
        assert!(html.contains("role=\"alert\"") && html.contains("aria-label=\"Heads up\""));
    }

    #[test]
    fn untrusted_text_cannot_inject_markup_or_scripts() {
        let evil = "<script>alert(1)</script>\" onmouseover=\"x";
        let mut node = WidgetNode::text(Button, evil);
        node.label = Some(evil.into());
        let html = render_html(&node);
        assert!(!html.contains("<script>"));
        assert!(!html.contains("\" onmouseover=\""));
        assert!(html.contains("&lt;script&gt;"));
    }

    #[test]
    fn image_urls_are_scheme_checked_and_alt_always_present() {
        let mut img = WidgetNode::new(Image);
        img.src = Some("javascript:alert(1)".into());
        let html = render_html(&img);
        assert!(!html.contains("src=") && html.contains("alt=\"\""));
        for bad in ["JaVaScRiPt:alert(1)", " java\nscript:x", "data:text/html,<b>", "data:image/svg+xml,<svg onload=x>", "vbscript:x"] {
            img.src = Some(bad.into());
            assert!(!render_html(&img).contains("src="), "{bad}");
        }
        for good in ["https://example.com/a.png", "images/a.png", "/a.png", "data:image/png;base64,AAAA", "a:b/c"] {
            img.src = Some(good.into());
            let html = render_html(&img);
            // "a:b/c" has an unknown scheme and must be rejected.
            assert_eq!(html.contains("src="), good != "a:b/c", "{good}");
        }
        img.src = Some("x.png".into());
        img.label = Some("Logo".into());
        assert!(render_html(&img).contains("alt=\"Logo\""));
    }

    #[test]
    fn inline_styles_are_filtered() {
        let mut node = WidgetNode::new(Container);
        node.style = vec![
            ("color".into(), "red".into()),
            ("background".into(), "url(http://evil)".into()),
            ("width".into(), "1px;position:fixed".into()),
            ("Bad Prop".into(), "x".into()),
            ("margin".into(), "0 auto".into()),
        ];
        let html = render_html(&node);
        assert!(html.contains("color:red;") && html.contains("margin:0 auto;"));
        assert!(!html.contains("url(") && !html.contains("position:fixed") && !html.contains("Bad"));
    }

    #[test]
    fn tokens_generate_css_custom_properties() {
        let css = tokens_css(&DesignTokens::default());
        assert!(css.contains("--nv-background: rgb(250, 250, 252);"));
        assert!(css.contains("--nv-accent: rgb(40, 110, 220);"));
        assert!(css.contains("--nv-spacing-xs: 4px;") && css.contains("--nv-spacing-sm: 8px;"));
    }

    #[test]
    fn document_wraps_tree_with_escaped_title() {
        let doc = render_document("A & <B>", &WidgetNode::text(Label, "x"), &DesignTokens::default());
        assert!(doc.starts_with("<!doctype html>") && doc.contains("<title>A &amp; &lt;B&gt;</title>"));
        assert!(doc.contains("<span>x</span>") && doc.contains("--nv-surface"));
    }

    #[test]
    fn dom_events_translate_to_native_codes() {
        let ev = |kind: &str| DomEvent { kind: kind.into(), control_id: Some(7), x: 3, y: 4, button: 1, key_code: 65, wheel_delta: -120 };
        assert_eq!(translate_dom_event(&ev("click")), Some((EVENT_CONTROL_ACTIVATED, [7, 0, 0])));
        assert_eq!(translate_dom_event(&ev("input")), Some((EVENT_CONTROL_CHANGED, [7, 0, 0])));
        assert_eq!(translate_dom_event(&ev("keydown")), Some((EVENT_KEY_DOWN, [65, 0, 0])));
        assert_eq!(translate_dom_event(&ev("pointerdown")), Some((EVENT_POINTER_DOWN, [3, 4, 1])));
        assert_eq!(translate_dom_event(&ev("wheel")), Some((EVENT_POINTER_WHEEL, [3, 4, -120])));
        assert_eq!(translate_dom_event(&ev("pointercancel")), Some((EVENT_POINTER_CANCELLED, [0, 0, 0])));
        assert_eq!(translate_dom_event(&ev("contextmenu")), None);
        let mut anon = ev("click");
        anon.control_id = None;
        assert_eq!(translate_dom_event(&anon), None);
    }
}
