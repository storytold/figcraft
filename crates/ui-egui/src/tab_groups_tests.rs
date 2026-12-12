//! Tab groups in the tab bar (gap 39): a group's header names it with its state for screen readers,
//! folds and unfolds its tabs by mouse and keyboard, the arrows move the keyboard through headers
//! and tabs, and a tab's menu and a drop on a header put tabs in groups.

use egui::accesskit::{Action, ActionRequest, NodeId, Role, TreeId};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2};
use figcraft_engine::Session;
use serde_json::json;

use crate::present_tests::Ui;

/// The tab bar's controls: role, label, whether it shows what it holds, middle and node.
struct Control {
    role: Role,
    label: String,
    expanded: Option<bool>,
    at: Pos2,
    node: NodeId,
}

fn controls(u: &mut Ui) -> Vec<Control> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let update = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    update
        .nodes
        .into_iter()
        .filter_map(|(node, n)| {
            let b = n.bounds()?;
            let at = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
            (at.y < crate::tabs::HEIGHT).then(|| Control {
                role: n.role(),
                label: n.label().unwrap_or_default().to_string(),
                expanded: n.is_expanded(),
                at,
                node,
            })
        })
        .collect()
}

fn header(u: &mut Ui) -> Control {
    controls(u).into_iter().find(|c| c.role == Role::Button && c.label.starts_with("Review, tab group")).expect("the group's header")
}

/// The file tabs' names, from the strip's start.
fn tabs(u: &mut Ui) -> Vec<String> {
    let mut tabs: Vec<Control> = controls(u).into_iter().filter(|c| c.role == Role::Tab && c.label != "Home").collect();
    tabs.sort_by(|a, b| a.at.x.total_cmp(&b.at.x));
    tabs.into_iter().map(|c| c.label).collect()
}

fn click(u: &mut Ui, at: Pos2, button: PointerButton) {
    for pressed in [true, false] {
        u.frame(vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button, pressed, modifiers: Default::default() }]);
    }
}

fn key(u: &mut Ui, key: Key) {
    for pressed in [true, false] {
        u.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
    }
}

/// Three files, the last two in the group "Review".
fn grouped() -> Ui {
    let mut u = Ui::new(Session::new());
    u.run("file.new", json!({"name": "Two"}));
    u.run("file.new", json!({"name": "Three"}));
    u.run("tabGroup.create", json!({"tabs": [1, 2], "name": "Review"}));
    u
}

#[test]
fn a_folded_group_hides_its_tabs_and_says_so() {
    let mut u = grouped();
    let h = header(&mut u);
    assert_eq!(h.label, "Review, tab group");
    assert_eq!(h.expanded, Some(true));
    assert_eq!(tabs(&mut u), ["Untitled", "Two, in group Review", "Three, in group Review"], "the group's tabs name it: colour isn't all");
    click(&mut u, h.at, PointerButton::Primary);
    assert!(u.app.session.tab_groups.list[0].folded);
    assert_eq!(header(&mut u).expanded, Some(false));
    assert_eq!(tabs(&mut u), ["Untitled"], "a folded group's tabs are hidden");
    click(&mut u, h.at, PointerButton::Primary);
    assert_eq!(tabs(&mut u).len(), 3, "and back");
}

#[test]
fn the_arrows_move_through_headers_and_tabs_and_enter_folds() {
    let mut u = grouped();
    let first = controls(&mut u).into_iter().find(|c| c.role == Role::Tab && c.label == "Untitled").expect("the first file's tab");
    u.frame(vec![Event::AccessKitActionRequest(ActionRequest {
        action: Action::Focus,
        target_tree: TreeId::ROOT,
        target_node: first.node,
        data: None,
    })]);
    key(&mut u, Key::ArrowRight);
    u.frame(vec![]);
    assert!(crate::a11y::focused_name(&u.ctx).starts_with("Review, tab group"), "on to the header: {}", crate::a11y::focused_name(&u.ctx));
    key(&mut u, Key::ArrowRight);
    u.frame(vec![]);
    assert!(crate::a11y::focused_name(&u.ctx).starts_with("Two"), "on to the group's first tab");
    key(&mut u, Key::ArrowLeft);
    key(&mut u, Key::Enter);
    u.frame(vec![]);
    assert!(u.app.session.tab_groups.list[0].folded, "Enter on the header folds the group");
    assert!(crate::a11y::focused_name(&u.ctx).starts_with("Review"), "the header keeps the keyboard");
}

#[test]
fn a_tabs_menu_groups_it_and_a_drop_on_a_header_joins_the_group() {
    let mut u = grouped();
    let first = controls(&mut u).into_iter().find(|c| c.role == Role::Tab && c.label == "Untitled").unwrap();
    // Dragged onto the header: in the group, after its tabs.
    let h = header(&mut u);
    u.frame(vec![
        Event::PointerMoved(first.at),
        Event::PointerButton { pos: first.at, button: PointerButton::Primary, pressed: true, modifiers: Default::default() },
    ]);
    for k in 1..=10 {
        u.frame(vec![Event::PointerMoved(first.at + (h.at - first.at) * (k as f32 / 10.0))]);
    }
    u.frame(vec![Event::PointerButton { pos: h.at, button: PointerButton::Primary, pressed: false, modifiers: Default::default() }]);
    u.frame(vec![]);
    let g = &u.app.session.tab_groups.list[0];
    assert_eq!(g.tabs.len(), 3, "the dropped tab joined");
    assert_eq!(u.app.session.docs.last().map(|d| d.doc.name.as_str()), Some("Untitled"));
    // Its menu takes it out again, and into a group of its own.
    let at = controls(&mut u).into_iter().find(|c| c.label.starts_with("Untitled")).unwrap().at;
    click(&mut u, at, PointerButton::Secondary);
    let leave = controls_anywhere(&mut u, "Remove from group");
    click(&mut u, leave, PointerButton::Primary);
    assert_eq!(u.app.session.tab_groups.list[0].tabs.len(), 2);
    let at = controls(&mut u).into_iter().find(|c| c.label == "Untitled").unwrap().at;
    click(&mut u, at, PointerButton::Secondary);
    let new = controls_anywhere(&mut u, "Add tab to new group");
    click(&mut u, new, PointerButton::Primary);
    assert_eq!(u.app.session.tab_groups.list.len(), 2);
}

/// The middle of the control labelled `label`, wherever it is (a menu's row).
fn controls_anywhere(u: &mut Ui, label: &str) -> Pos2 {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let update = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    update
        .nodes
        .into_iter()
        .find(|(_, n)| n.label().is_some_and(|l| l.trim() == label))
        .and_then(|(_, n)| n.bounds())
        .map(|b| pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
        .unwrap_or_else(|| panic!("no {label:?}"))
}
