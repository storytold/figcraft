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

/// Press on `from`, move to `to` in steps, let go there.
fn drag(u: &mut Ui, from: Pos2, to: Pos2) {
    u.frame(vec![
        Event::PointerMoved(from),
        Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Default::default() },
    ]);
    for k in 1..=10 {
        u.frame(vec![Event::PointerMoved(from + (to - from) * (k as f32 / 10.0))]);
    }
    u.frame(vec![Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Default::default() }]);
    u.frame(vec![]);
}

fn tab_at(u: &mut Ui, name: &str) -> Pos2 {
    controls(u).into_iter().find(|c| c.role == Role::Tab && c.label.starts_with(name)).map(|c| c.at).unwrap_or_else(|| panic!("no tab {name:?}"))
}

#[test]
fn a_group_name_is_typed_a_key_at_a_time_with_spaces_between_words() {
    let mut u = grouped();
    let h = header(&mut u);
    click(&mut u, h.at, PointerButton::Secondary);
    let field = controls_anywhere(&mut u, "Group name");
    // A click in the field leaves the menu open, with the keyboard in the field.
    click(&mut u, field, PointerButton::Primary);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Group name");
    // Clear the name, then type the new one key by key, each in a frame of its own.
    for _ in 0.."Review".len() {
        key(&mut u, Key::Backspace);
    }
    for c in "Design Review".chars() {
        u.frame(vec![Event::Text(c.to_string())]);
    }
    u.frame(vec![]);
    assert_eq!(u.app.session.tab_groups.list[0].name, "Design Review");
}

#[test]
fn a_tab_dropped_past_its_group_in_empty_strip_space_leaves_it() {
    // Every tab shown is in the group.
    let mut u = Ui::new(Session::new());
    u.run("file.new", json!({"name": "Two"}));
    u.run("tabGroup.create", json!({"tabs": [0, 1], "name": "Review"}));
    let first = tab_at(&mut u, "Untitled");
    let last = tab_at(&mut u, "Two");
    drag(&mut u, first, last + egui::vec2(400.0, 0.0));
    let g = &u.app.session.tab_groups.list[0];
    let untitled = u.app.session.docs.iter().find(|d| d.doc.name == "Untitled").unwrap().uid;
    assert!(!g.tabs.contains(&untitled), "out of the group");
    assert_eq!(g.tabs.len(), 1);
    assert_eq!(u.app.session.docs.last().map(|d| d.doc.name.as_str()), Some("Untitled"), "after it");

    // The only tab, alone in its group.
    let mut u = Ui::new(Session::new());
    u.run("tabGroup.create", json!({"tabs": [0], "name": "Review"}));
    let only = tab_at(&mut u, "Untitled");
    drag(&mut u, only, only + egui::vec2(400.0, 0.0));
    assert!(u.app.session.tab_groups.list.is_empty(), "the group is gone with its tab out of it");
    assert_eq!(u.app.session.docs.len(), 1);
}

#[test]
fn the_menu_of_tabs_that_did_not_fit_names_a_folded_group_and_unfolds_it() {
    let mut u = Ui::new(Session::new());
    u.size = egui::vec2(700.0, 600.0);
    for k in 1..12 {
        u.run("file.new", json!({"name": format!("File {k}")}));
    }
    u.run("file.new", json!({"name": "Hidden one"}));
    u.run("file.new", json!({"name": "Hidden two"}));
    u.run("tabGroup.create", json!({"tabs": [12, 13], "name": "Review", "folded": true}));
    u.run("doc.switch", json!({"index": 0}));
    let more = controls(&mut u).into_iter().find(|c| c.label == "Open files").expect("tabs that did not fit");
    assert!(!controls(&mut u).iter().any(|c| c.label.starts_with("Review")), "the group's header did not fit");
    click(&mut u, more.at, PointerButton::Primary);
    let entry = controls_anywhere(&mut u, "Review, tab group, folded");
    let update = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    assert!(!update.nodes.iter().any(|(_, n)| n.label().is_some_and(|l| l.contains("Hidden"))), "a folded group's tabs stay hidden");
    for _ in 0..30 {
        u.frame(vec![Event::PointerMoved(entry)]);
    }
    let unfold = controls_anywhere(&mut u, "Unfold group");
    click(&mut u, unfold, PointerButton::Primary);
    assert!(!u.app.session.tab_groups.list[0].folded);
}

#[test]
fn a_tab_moved_to_a_new_window_by_command_leaves_its_group() {
    let mut u = grouped();
    u.ctx.set_embed_viewports(false);
    u.frame(vec![]);
    let two = u.app.session.docs[1].uid;
    crate::control::handle(&mut u.app, &u.ctx, "window.new", &json!({"index": 1})).unwrap();
    assert!(u.app.session.tab_groups.of(two).is_none(), "a group stays in its window");
    assert_eq!(u.app.session.tab_groups.list[0].tabs.len(), 1);
}
