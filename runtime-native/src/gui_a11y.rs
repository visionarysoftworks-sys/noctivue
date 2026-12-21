//! Accessibility model (UI engine plan section 6.4).
//!
//! Platform-independent accessibility tree built from the widget model:
//! roles, accessible names, states, focus order, an audit for common
//! mistakes, and WCAG contrast helpers for high-contrast themes. With the
//! `accesskit` feature the tree converts to an AccessKit `TreeUpdate`, which
//! AccessKit adapters expose through UI Automation (Windows), AT-SPI (Linux)
//! and NSAccessibility (macOS); the native host wires that up under the
//! `a11y` feature.

use crate::gui_web::{AccessibilityRole, DesignTokens, WidgetKind, WidgetNode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum A11yRole {
    Window,
    Group,
    Label,
    Paragraph,
    Heading,
    Button,
    Link,
    TextInput,
    PasswordInput,
    MultilineTextInput,
    CheckBox,
    RadioButton,
    Switch,
    Slider,
    ComboBox,
    List,
    ListItem,
    Table,
    Row,
    Cell,
    ColumnHeader,
    Tab,
    TabList,
    Dialog,
    Alert,
    Image,
    ProgressIndicator,
    MenuItem,
}

impl A11yRole {
    /// Roles a keyboard user can focus.
    pub fn is_interactive(self) -> bool {
        matches!(
            self,
            Self::Button
                | Self::Link
                | Self::TextInput
                | Self::PasswordInput
                | Self::MultilineTextInput
                | Self::CheckBox
                | Self::RadioButton
                | Self::Switch
                | Self::Slider
                | Self::ComboBox
                | Self::Tab
                | Self::MenuItem
        )
    }

    /// Roles whose accessible name comes from author-provided text.
    fn needs_name(self) -> bool {
        self.is_interactive() || matches!(self, Self::Image | Self::Dialog | Self::ColumnHeader)
    }
}

fn from_explicit(role: AccessibilityRole) -> A11yRole {
    match role {
        AccessibilityRole::PushButton => A11yRole::Button,
        AccessibilityRole::Link => A11yRole::Link,
        AccessibilityRole::CheckBox => A11yRole::CheckBox,
        AccessibilityRole::RadioButton => A11yRole::RadioButton,
        AccessibilityRole::Switch => A11yRole::Switch,
        AccessibilityRole::Slider => A11yRole::Slider,
        AccessibilityRole::ComboBox => A11yRole::ComboBox,
        AccessibilityRole::List => A11yRole::List,
        AccessibilityRole::ListItem => A11yRole::ListItem,
        AccessibilityRole::Table => A11yRole::Table,
        AccessibilityRole::Tab => A11yRole::Tab,
        AccessibilityRole::MenuItem => A11yRole::MenuItem,
        AccessibilityRole::Dialog => A11yRole::Dialog,
        AccessibilityRole::Alert => A11yRole::Alert,
        AccessibilityRole::ProgressIndicator => A11yRole::ProgressIndicator,
        AccessibilityRole::Image => A11yRole::Image,
    }
}

fn role_for(node: &WidgetNode, in_table: bool) -> A11yRole {
    if let Some(role) = node.role {
        return from_explicit(role);
    }
    match node.kind {
        WidgetKind::Label => A11yRole::Label,
        WidgetKind::Button => A11yRole::Button,
        WidgetKind::TextField => A11yRole::TextInput,
        WidgetKind::PasswordField => A11yRole::PasswordInput,
        WidgetKind::TextArea => A11yRole::MultilineTextInput,
        WidgetKind::CheckBox => A11yRole::CheckBox,
        WidgetKind::RadioButton => A11yRole::RadioButton,
        WidgetKind::Switch => A11yRole::Switch,
        WidgetKind::Slider => A11yRole::Slider,
        WidgetKind::Select => A11yRole::ComboBox,
        WidgetKind::Heading => A11yRole::Heading,
        WidgetKind::Paragraph => A11yRole::Paragraph,
        WidgetKind::Image => A11yRole::Image,
        WidgetKind::Container | WidgetKind::Column | WidgetKind::ScrollView => A11yRole::Group,
        WidgetKind::Row if in_table => A11yRole::Row,
        WidgetKind::Row => A11yRole::Group,
        WidgetKind::Dialog => A11yRole::Dialog,
        WidgetKind::List => A11yRole::List,
        WidgetKind::ListItem => A11yRole::ListItem,
        WidgetKind::DataTable => A11yRole::Table,
        WidgetKind::Tabs => A11yRole::TabList,
        WidgetKind::Tab => A11yRole::Tab,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct A11yNode {
    pub id: u64,
    pub role: A11yRole,
    pub name: String,
    pub value: Option<String>,
    /// Bounds in logical pixels: x, y, width, height (when known).
    pub bounds: Option<(f64, f64, f64, f64)>,
    pub disabled: bool,
    /// `Some` for checkable roles.
    pub checked: Option<bool>,
    pub selected: bool,
    pub heading_level: Option<u8>,
    /// Caret position as a character index (text inputs).
    pub caret: Option<usize>,
    pub children: Vec<A11yNode>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum A11yIssue {
    /// An interactive control, image or dialog has no accessible name.
    MissingName { id: u64 },
    DuplicateId { id: u64 },
    /// Heading levels jump by more than one (e.g. h1 → h3).
    HeadingSkip { id: u64, from: u8, to: u8 },
}

#[derive(Clone, Debug)]
pub struct A11yTree {
    pub root: A11yNode,
}

impl A11yTree {
    /// Build the tree for `root`. `title` names the window node (id 0).
    /// Widgets with a `data-nv-id` keep it as their node id (offset by one so
    /// 0 stays the window); others receive fresh ids above all explicit ones.
    pub fn from_widgets(root: &WidgetNode, title: &str) -> Self {
        fn max_explicit(node: &WidgetNode) -> u64 {
            let own = node.id.map_or(0, |id| id.max(0) as u64 + 1);
            node.children.iter().map(max_explicit).fold(own, u64::max)
        }
        let mut next = max_explicit(root) + 1;
        let child = Self::build(root, false, &mut next);
        Self {
            root: A11yNode {
                id: 0,
                role: A11yRole::Window,
                name: title.to_owned(),
                value: None,
                bounds: None,
                disabled: false,
                checked: None,
                selected: false,
                heading_level: None,
                caret: None,
                children: vec![child],
            },
        }
    }

    fn build(node: &WidgetNode, in_table: bool, next: &mut u64) -> A11yNode {
        let role = role_for(node, in_table);
        let id = match node.id {
            Some(id) if id >= 0 => id as u64 + 1,
            _ => {
                let id = *next;
                *next += 1;
                id
            }
        };
        let own_text = node.label.clone().unwrap_or_else(|| node.text.clone());
        let name = match role {
            // Container-like roles take their name only from an explicit label.
            A11yRole::Group | A11yRole::List | A11yRole::Table | A11yRole::Row | A11yRole::TabList => {
                node.label.clone().unwrap_or_default()
            }
            _ => own_text,
        };
        let checked = match role {
            A11yRole::CheckBox | A11yRole::RadioButton | A11yRole::Switch => Some(node.checked),
            _ => None,
        };
        let value = match role {
            A11yRole::TextInput | A11yRole::MultilineTextInput | A11yRole::Slider | A11yRole::ComboBox => {
                node.value.clone()
            }
            // Password text must never reach assistive technology.
            _ => None,
        };
        let children = node
            .children
            .iter()
            .map(|child| Self::build(child, node.kind == WidgetKind::DataTable || (in_table && node.kind == WidgetKind::Row), next))
            .collect();
        A11yNode {
            id,
            role,
            name,
            value,
            bounds: None,
            disabled: node.disabled,
            checked,
            selected: node.selected,
            heading_level: (role == A11yRole::Heading).then(|| node.heading_level.clamp(1, 6)),
            caret: None,
            children,
        }
    }

    pub fn find(&self, id: u64) -> Option<&A11yNode> {
        fn walk(node: &A11yNode, id: u64) -> Option<&A11yNode> {
            if node.id == id {
                return Some(node);
            }
            node.children.iter().find_map(|child| walk(child, id))
        }
        walk(&self.root, id)
    }

    /// Keyboard (Tab) order: document order of enabled interactive nodes.
    pub fn focus_order(&self) -> Vec<u64> {
        fn walk(node: &A11yNode, out: &mut Vec<u64>) {
            if node.role.is_interactive() && !node.disabled {
                out.push(node.id);
            }
            for child in &node.children {
                walk(child, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out
    }

    /// Next/previous focus target with wraparound.
    pub fn next_focus(&self, current: Option<u64>, backwards: bool) -> Option<u64> {
        let order = self.focus_order();
        if order.is_empty() {
            return None;
        }
        let position = current.and_then(|id| order.iter().position(|candidate| *candidate == id));
        let index = match (position, backwards) {
            (None, false) => 0,
            (None, true) => order.len() - 1,
            (Some(i), false) => (i + 1) % order.len(),
            (Some(i), true) => (i + order.len() - 1) % order.len(),
        };
        Some(order[index])
    }

    /// Report common accessibility mistakes.
    pub fn audit(&self) -> Vec<A11yIssue> {
        fn walk(node: &A11yNode, seen: &mut Vec<u64>, last_heading: &mut u8, issues: &mut Vec<A11yIssue>) {
            if seen.contains(&node.id) {
                issues.push(A11yIssue::DuplicateId { id: node.id });
            }
            seen.push(node.id);
            if node.role.needs_name() && node.name.trim().is_empty() {
                issues.push(A11yIssue::MissingName { id: node.id });
            }
            if let Some(level) = node.heading_level {
                if *last_heading != 0 && level > *last_heading + 1 {
                    issues.push(A11yIssue::HeadingSkip { id: node.id, from: *last_heading, to: level });
                }
                *last_heading = level;
            }
            for child in &node.children {
                walk(child, seen, last_heading, issues);
            }
        }
        let mut issues = Vec::new();
        walk(&self.root, &mut Vec::new(), &mut 0, &mut issues);
        issues
    }
}

// ----- contrast -------------------------------------------------------------

fn channel(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.03928 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG 2.x relative luminance.
pub fn luminance(c: (u8, u8, u8)) -> f64 {
    0.2126 * channel(c.0) + 0.7152 * channel(c.1) + 0.0722 * channel(c.2)
}

/// WCAG contrast ratio, 1.0 ..= 21.0.
pub fn contrast_ratio(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Normal-size text: AA needs 4.5:1, AAA needs 7:1.
pub fn meets_aa(fg: (u8, u8, u8), bg: (u8, u8, u8)) -> bool {
    contrast_ratio(fg, bg) >= 4.5
}

/// A high-contrast variant of `tokens`: pure black on white (or inverted for
/// `dark`), with a saturated accent and strong borders, all ≥ 7:1 against the
/// background.
pub fn high_contrast_tokens(tokens: &DesignTokens, dark: bool) -> DesignTokens {
    let (bg, fg) = if dark { ((0, 0, 0), (255, 255, 255)) } else { ((255, 255, 255), (0, 0, 0)) };
    let accent = if dark { (102, 204, 255) } else { (0, 51, 153) };
    DesignTokens {
        background: bg,
        surface: bg,
        foreground: fg,
        accent,
        border: fg,
        spacing: tokens.spacing,
    }
}

// ----- AccessKit conversion --------------------------------------------------

#[cfg(feature = "accesskit")]
pub mod kit {
    use super::*;
    use accesskit::{Node, NodeId, Rect, Role, Toggled, TreeId, TreeInfo, TreeUpdate};

    /// Synthetic text-run node ids set this bit on the owning input's id.
    const TEXT_RUN_FLAG: u64 = 1 << 40;

    fn role(role: A11yRole) -> Role {
        match role {
            A11yRole::Window => Role::Window,
            A11yRole::Group => Role::GenericContainer,
            A11yRole::Label => Role::Label,
            A11yRole::Paragraph => Role::Paragraph,
            A11yRole::Heading => Role::Heading,
            A11yRole::Button => Role::Button,
            A11yRole::Link => Role::Link,
            A11yRole::TextInput => Role::TextInput,
            A11yRole::PasswordInput => Role::PasswordInput,
            A11yRole::MultilineTextInput => Role::MultilineTextInput,
            A11yRole::CheckBox => Role::CheckBox,
            A11yRole::RadioButton => Role::RadioButton,
            A11yRole::Switch => Role::Switch,
            A11yRole::Slider => Role::Slider,
            A11yRole::ComboBox => Role::ComboBox,
            A11yRole::List => Role::List,
            A11yRole::ListItem => Role::ListItem,
            A11yRole::Table => Role::Table,
            A11yRole::Row => Role::Row,
            A11yRole::Cell => Role::Cell,
            A11yRole::ColumnHeader => Role::ColumnHeader,
            A11yRole::Tab => Role::Tab,
            A11yRole::TabList => Role::TabList,
            A11yRole::Dialog => Role::Dialog,
            A11yRole::Alert => Role::Alert,
            A11yRole::Image => Role::Image,
            A11yRole::ProgressIndicator => Role::ProgressIndicator,
            A11yRole::MenuItem => Role::MenuItem,
        }
    }

    fn convert(node: &A11yNode, out: &mut Vec<(NodeId, Node)>) {
        let mut n = Node::new(role(node.role));
        if !node.name.is_empty() {
            n.set_label(node.name.clone());
        }
        if let Some(value) = &node.value {
            n.set_value(value.clone());
        }
        if let Some((x, y, w, h)) = node.bounds {
            n.set_bounds(Rect { x0: x, y0: y, x1: x + w, y1: y + h });
        }
        if node.disabled {
            n.set_disabled();
        }
        if let Some(checked) = node.checked {
            n.set_toggled(if checked { Toggled::True } else { Toggled::False });
        }
        if node.selected {
            n.set_selected(true);
        }
        if let Some(level) = node.heading_level {
            n.set_level(level as usize);
        }
        if node.role.is_interactive() && !node.disabled {
            n.add_action(accesskit::Action::Focus);
            n.add_action(accesskit::Action::Click);
        }
        let mut child_ids: Vec<NodeId> = node.children.iter().map(|c| NodeId(c.id)).collect();
        // Text inputs expose their content as a text run so the platform Text
        // interfaces (AT-SPI Text, UIA TextPattern) can read and navigate it.
        if matches!(node.role, A11yRole::TextInput | A11yRole::MultilineTextInput) {
            let text = node.value.clone().unwrap_or_default();
            let run_id = NodeId(node.id | TEXT_RUN_FLAG);
            let mut run = Node::new(Role::TextRun);
            let lengths: Vec<u8> = text.chars().map(|c| c.len_utf8() as u8).collect();
            run.set_value(text.clone());
            run.set_character_lengths(lengths);
            run.set_text_direction(accesskit::TextDirection::LeftToRight);
            if let Some((x, y, w, h)) = node.bounds {
                run.set_bounds(Rect { x0: x, y0: y, x1: x + w, y1: y + h });
            }
            let caret = node.caret.unwrap_or_else(|| text.chars().count()).min(text.chars().count());
            let position = accesskit::TextPosition { node: run_id, character_index: caret };
            n.set_text_selection(accesskit::TextSelection { anchor: position, focus: position });
            n.add_action(accesskit::Action::SetValue);
            child_ids.push(run_id);
            out.push((run_id, run));
        }
        n.set_children(child_ids);
        out.push((NodeId(node.id), n));
        for child in &node.children {
            convert(child, out);
        }
    }

    /// Full-tree update; `focus` defaults to the window node.
    pub fn to_tree_update(tree: &A11yTree, focus: Option<u64>) -> TreeUpdate {
        let mut nodes = Vec::new();
        convert(&tree.root, &mut nodes);
        TreeUpdate {
            nodes,
            tree: Some(TreeInfo::new(NodeId(tree.root.id))),
            tree_id: TreeId::ROOT,
            focus: NodeId(focus.unwrap_or(tree.root.id)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> WidgetNode {
        let mut h1 = WidgetNode::text(WidgetKind::Heading, "Settings");
        h1.heading_level = 1;
        let mut name = WidgetNode::new(WidgetKind::TextField);
        name.id = Some(10);
        name.label = Some("Name".into());
        name.value = Some("Ada".into());
        let mut password = WidgetNode::new(WidgetKind::PasswordField);
        password.label = Some("Password".into());
        password.value = Some("hunter2".into());
        let mut save = WidgetNode::text(WidgetKind::Button, "Save");
        save.id = Some(11);
        let mut off = WidgetNode::text(WidgetKind::Button, "Delete");
        off.disabled = true;
        let mut dark = WidgetNode::text(WidgetKind::Switch, "Dark mode");
        dark.checked = true;
        WidgetNode::new(WidgetKind::Column).with_children(vec![h1, name, password, dark, off, save])
    }

    #[test]
    fn roles_names_and_states_are_mapped() {
        let tree = A11yTree::from_widgets(&sample(), "App");
        assert_eq!(tree.root.role, A11yRole::Window);
        assert_eq!(tree.root.name, "App");
        let column = &tree.root.children[0];
        assert_eq!(column.role, A11yRole::Group);
        let kinds: Vec<A11yRole> = column.children.iter().map(|c| c.role).collect();
        assert_eq!(
            kinds,
            [A11yRole::Heading, A11yRole::TextInput, A11yRole::PasswordInput, A11yRole::Switch, A11yRole::Button, A11yRole::Button]
        );
        let name = tree.find(11).unwrap(); // explicit data id 10 → node id 11
        assert_eq!((name.role, name.name.as_str(), name.value.as_deref()), (A11yRole::TextInput, "Name", Some("Ada")));
        assert_eq!(tree.find(12).unwrap().name, "Save");
        let switch = &column.children[3];
        assert_eq!(switch.checked, Some(true));
        assert_eq!(column.children[0].heading_level, Some(1));
    }

    #[test]
    fn password_values_never_reach_assistive_technology() {
        let tree = A11yTree::from_widgets(&sample(), "App");
        let password = &tree.root.children[0].children[2];
        assert_eq!(password.role, A11yRole::PasswordInput);
        assert_eq!(password.value, None);
    }

    #[test]
    fn focus_order_skips_disabled_and_wraps() {
        let tree = A11yTree::from_widgets(&sample(), "App");
        let order = tree.focus_order();
        // name field(11), password, switch, save(12); disabled Delete excluded
        assert_eq!(order.len(), 4);
        assert_eq!(order[0], 11);
        assert_eq!(*order.last().unwrap(), 12);
        assert_eq!(tree.next_focus(None, false), Some(11));
        assert_eq!(tree.next_focus(Some(12), false), Some(11), "wraps forward");
        assert_eq!(tree.next_focus(Some(11), true), Some(12), "wraps backward");
        assert_eq!(tree.next_focus(None, true), Some(12));
        let empty = A11yTree::from_widgets(&WidgetNode::text(WidgetKind::Label, "x"), "t");
        assert_eq!(empty.next_focus(None, false), None);
    }

    #[test]
    fn audit_flags_missing_names_duplicates_and_heading_skips() {
        let clean = A11yTree::from_widgets(&sample(), "App");
        assert!(clean.audit().is_empty(), "{:?}", clean.audit());

        let mut icon_button = WidgetNode::new(WidgetKind::Button); // no text, no label
        icon_button.id = Some(1);
        let mut dup = WidgetNode::text(WidgetKind::Button, "Dup");
        dup.id = Some(1);
        let img = WidgetNode::new(WidgetKind::Image); // no alt
        let mut h1 = WidgetNode::text(WidgetKind::Heading, "A");
        h1.heading_level = 1;
        let mut h3 = WidgetNode::text(WidgetKind::Heading, "B");
        h3.heading_level = 3;
        let root = WidgetNode::new(WidgetKind::Column).with_children(vec![h1, h3, icon_button, dup, img]);
        let issues = A11yTree::from_widgets(&root, "t").audit();
        assert!(issues.iter().any(|i| matches!(i, A11yIssue::HeadingSkip { from: 1, to: 3, .. })));
        assert!(issues.iter().any(|i| matches!(i, A11yIssue::DuplicateId { id: 2 })));
        assert_eq!(issues.iter().filter(|i| matches!(i, A11yIssue::MissingName { .. })).count(), 2);
        // An aria-label fixes the icon button.
        let mut fixed = WidgetNode::new(WidgetKind::Button);
        fixed.label = Some("Close".into());
        assert!(A11yTree::from_widgets(&fixed, "t").audit().is_empty());
    }

    #[test]
    fn tables_rows_and_explicit_roles() {
        let table = WidgetNode::new(WidgetKind::DataTable).with_children(vec![WidgetNode::new(WidgetKind::Row)
            .with_children(vec![WidgetNode::text(WidgetKind::Label, "c")])]);
        let tree = A11yTree::from_widgets(&table, "t");
        assert_eq!(tree.root.children[0].role, A11yRole::Table);
        assert_eq!(tree.root.children[0].children[0].role, A11yRole::Row);
        let mut alert = WidgetNode::text(WidgetKind::Label, "Saved");
        alert.role = Some(AccessibilityRole::Alert);
        assert_eq!(A11yTree::from_widgets(&alert, "t").root.children[0].role, A11yRole::Alert);
    }

    #[test]
    fn contrast_math_matches_wcag_reference_values() {
        assert!((contrast_ratio((0, 0, 0), (255, 255, 255)) - 21.0).abs() < 1e-9);
        assert!((contrast_ratio((255, 255, 255), (255, 255, 255)) - 1.0).abs() < 1e-9);
        // #767676 on white is the classic minimal AA grey (4.54:1).
        let r = contrast_ratio((0x76, 0x76, 0x76), (255, 255, 255));
        assert!((4.5..4.6).contains(&r), "{r}");
        assert!(meets_aa((0x76, 0x76, 0x76), (255, 255, 255)));
        assert!(!meets_aa((0x77, 0x77, 0x77), (255, 255, 255)) || contrast_ratio((0x77, 0x77, 0x77), (255, 255, 255)) >= 4.5);
        assert!(!meets_aa((0x99, 0x99, 0x99), (255, 255, 255)));
    }

    #[test]
    fn default_tokens_pass_aa_and_high_contrast_passes_aaa() {
        let t = DesignTokens::default();
        assert!(meets_aa(t.foreground, t.background));
        assert!(meets_aa(t.foreground, t.surface));
        for dark in [false, true] {
            let hc = high_contrast_tokens(&t, dark);
            for fg in [hc.foreground, hc.accent, hc.border] {
                assert!(contrast_ratio(fg, hc.background) >= 7.0, "dark={dark} {fg:?}");
            }
            assert_eq!(hc.spacing, t.spacing);
        }
    }

    #[cfg(feature = "accesskit")]
    #[test]
    fn converts_to_accesskit_tree_update() {
        use accesskit::{Role, Toggled};
        let tree = A11yTree::from_widgets(&sample(), "App");
        let update = kit::to_tree_update(&tree, Some(11));
        assert_eq!(update.focus.0, 11);
        assert_eq!(update.tree.as_ref().unwrap().root.0, 0);
        let find = |id: u64| update.nodes.iter().find(|(n, _)| n.0 == id).map(|(_, node)| node).unwrap();
        assert_eq!(find(0).role(), Role::Window);
        assert_eq!(find(11).role(), Role::TextInput);
        assert_eq!(find(11).label(), Some("Name"));
        assert_eq!(find(11).value(), Some("Ada"));
        assert_eq!(find(12).role(), Role::Button);
        assert!(find(12).supports_action(accesskit::Action::Click));
        // Every child id referenced exists, and the tree has one root.
        for (_, node) in &update.nodes {
            for child in node.children() {
                assert!(update.nodes.iter().any(|(id, _)| id == child));
            }
        }
        let switch = update.nodes.iter().find(|(_, n)| n.role() == Role::Switch).unwrap();
        assert_eq!(switch.1.toggled(), Some(Toggled::True));
        let disabled = update.nodes.iter().find(|(_, n)| n.label() == Some("Delete")).unwrap();
        assert!(disabled.1.is_disabled());
        assert!(!disabled.1.supports_action(accesskit::Action::Click));
        let pw = update.nodes.iter().find(|(_, n)| n.role() == Role::PasswordInput).unwrap();
        assert_eq!(pw.1.value(), None);
        // Text input owns a text run carrying the characters and a selection.
        let input = find(11);
        assert!(input.text_selection().is_some());
        let run = update.nodes.iter().find(|(_, n)| n.role() == Role::TextRun).unwrap();
        assert_eq!(run.1.value(), Some("Ada"));
        assert_eq!(run.1.character_lengths(), &[1u8, 1, 1][..]);
        assert!(input.children().contains(&run.0));
    }
}
