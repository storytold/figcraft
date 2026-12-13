//! Accessibility, driven through egui headless: the AccessKit tree names the custom-painted widgets
//! (tools, layer rows, number fields, tabs, the canvas), and keyboard navigation: F6 cycles the
//! regions, Tab moves within one, arrows and Enter pick a tool, the arrows walk the layer rows,
//! a menu opened from the keyboard takes it and Escape gives it back, Escape returns to the
//! canvas where shortcuts work again, and a pointer press ends keyboard mode.

use egui::accesskit::{Node, Role, Toggled};
use egui::{Event, Key, Modifiers, Pos2, pos2};
use figcraft_doc::NodeId;
use figcraft_engine::{Session, ToolId};
use serde_json::json;

use crate::a11y::{Region, focused_name};
use crate::layers_drag_tests::Ui;

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

fn press(u: &mut Ui, key: Key, modifiers: Modifiers) {
    u.frame(vec![
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
        Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
    ]);
}

fn f6(u: &mut Ui, back: bool) {
    press(u, Key::F6, if back { Modifiers::SHIFT } else { Modifiers::NONE });
}

fn name(u: &Ui) -> String {
    focused_name(&u.ctx)
}

fn region(u: &Ui) -> Region {
    u.app.ui.nav.region
}

fn click(u: &mut Ui, at: Pos2) {
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
}

/// The middle of the control with the keyboard.
fn focused_at(u: &Ui) -> Pos2 {
    let id = u.ctx.memory(|m| m.focused()).unwrap();
    u.ctx.viewport(|v| v.prev_pass.widgets.get(id).map(|w| w.rect.center())).unwrap()
}

fn nothing_focused(u: &mut Ui) {
    u.ctx.memory_mut(|m| m.surrender_focus(m.focused().unwrap_or(egui::Id::NULL)));
    u.frame(vec![]);
    assert!(u.ctx.memory(|m| m.focused()).is_none());
}

/// Two rectangles, "Rect A" and "Rect B" (listed above A: it's on top), A selected.
fn setup() -> (Ui, NodeId, NodeId) {
    let mut s = Session::new();
    let a = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 30})).unwrap());
    let b = id(s.execute("shape.rectangle", &json!({"x": 100, "y": 30, "width": 20, "height": 20})).unwrap());
    s.execute("object.rename", &json!({"ids": [a], "name": "Rect A"})).unwrap();
    s.execute("object.rename", &json!({"ids": [b], "name": "Rect B"})).unwrap();
    s.execute("select.set", &json!({"ids": [a]})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    (u, a, b)
}

/// The nodes of the AccessKit tree a screen reader would get now.
fn tree(u: &mut Ui) -> Vec<Node> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    out.platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect()
}

fn find<'a>(nodes: &'a [Node], role: Role, label: &str) -> &'a Node {
    nodes.iter().find(|n| n.role() == role && n.label() == Some(label)).unwrap_or_else(|| panic!("no {role:?} named {label:?}"))
}

#[test]
fn the_screen_reader_tree_names_tools_layers_fields_tabs_and_the_canvas() {
    let (mut u, ..) = setup();
    let nodes = tree(&mut u);
    // Regions are named containers.
    find(&nodes, Role::Toolbar, "Tools");
    find(&nodes, Role::Pane, "Layers");
    find(&nodes, Role::Pane, "Design");
    // Tools: toggle buttons with their key, the current one pressed.
    let mv = find(&nodes, Role::Button, "Move");
    assert_eq!(mv.toggled(), Some(Toggled::True));
    assert_eq!(mv.keyboard_shortcut(), Some("V"));
    assert_eq!(find(&nodes, Role::Button, "Rectangle").toggled(), Some(Toggled::False));
    assert_eq!(find(&nodes, Role::Button, "Shape tools").is_expanded(), Some(false));
    // Layer rows: tree items with their type, level and selection.
    let a = find(&nodes, Role::TreeItem, "Rect A");
    assert_eq!((a.level(), a.is_selected(), a.description()), (Some(1), Some(true), Some("Rectangle")));
    assert_eq!(find(&nodes, Role::TreeItem, "Rect B").is_selected(), Some(false));
    // Number fields: name and value.
    let w = find(&nodes, Role::SpinButton, "Width");
    assert_eq!((w.value(), w.numeric_value()), (Some("40"), Some(40.0)));
    assert_eq!(find(&nodes, Role::SpinButton, "Rotation").value(), Some("0°"));
    // Tabs and dropdowns.
    assert_eq!(find(&nodes, Role::Tab, "Design").is_selected(), Some(true));
    assert_eq!(find(&nodes, Role::Tab, "Prototype").is_selected(), Some(false));
    assert_eq!(find(&nodes, Role::ComboBox, "Zoom").is_expanded(), Some(false));
    // Icon buttons are named by their tooltip.
    find(&nodes, Role::Button, "Add new page");
    // The canvas describes the selection.
    let canvas = find(&nodes, Role::Group, "Canvas");
    assert_eq!(canvas.description(), Some("Rect A, Rectangle, 40 by 30, selected"));
}

#[test]
fn f6_cycles_the_regions_and_lands_on_the_active_tool_and_the_selected_row() {
    let (mut u, ..) = setup();
    assert_eq!(region(&u), Region::Canvas);
    assert!(!u.app.ui.nav.keyboard);
    f6(&mut u, false);
    assert_eq!(region(&u), Region::Properties);
    assert!(u.app.ui.nav.keyboard, "keyboard mode: the focus ring shows");
    assert!(!name(&u).is_empty(), "a control in the properties panel has the keyboard");
    f6(&mut u, false);
    assert_eq!((region(&u), name(&u)), (Region::Toolbar, "Move".to_string()));
    f6(&mut u, false);
    assert_eq!((region(&u), name(&u)), (Region::Layers, "Rect A".to_string()));
    f6(&mut u, false);
    assert_eq!(region(&u), Region::Canvas);
    assert_eq!(name(&u), "Canvas");
    // Shift+F6 goes back.
    f6(&mut u, true);
    assert_eq!(region(&u), Region::Layers);
    // The commands do the same (menus, the control channel, MCP).
    u.app.run("view.previousRegion", json!({}));
    u.frame(vec![]);
    assert_eq!(region(&u), Region::Toolbar);
    // Hidden panels are skipped.
    u.app.run("view.toggleUi", json!({"on": true}));
    u.frame(vec![]);
    f6(&mut u, false);
    assert_eq!(region(&u), Region::Canvas);
    f6(&mut u, false);
    assert_eq!(region(&u), Region::Canvas, "only the canvas is shown");
}

#[test]
fn tab_walks_the_properties_controls_then_leaves_the_panel_in_the_framework_order() {
    let (mut u, a, _) = setup();
    f6(&mut u, false);
    assert_eq!(region(&u), Region::Properties);
    let mut seen = vec![name(&u)];
    for _ in 0..200 {
        press(&mut u, Key::Tab, Modifiers::NONE);
        if region(&u) != Region::Properties {
            break;
        }
        // Names repeat (unnamed stops, one "Apply variable" per field), so only leaving the panel shows Tab doesn't wrap.
        seen.push(name(&u));
    }
    assert_ne!(region(&u), Region::Properties, "Tab after the last Properties control leaves the panel");
    for want in ["Width", "Height", "Rotation", "Opacity"] {
        assert!(seen.iter().any(|n| n == want), "{want} not reached by Tab: {seen:?}");
    }
    // Tab moved the keyboard, not the selection.
    assert_eq!(u.app.session.selection(), vec![a]);
}

#[test]
fn enter_edits_a_focused_field_up_steps_it_and_tab_commits_and_moves_on() {
    let (mut u, a, _) = setup();
    f6(&mut u, false);
    for _ in 0..100 {
        if name(&u) == "Width" {
            break;
        }
        press(&mut u, Key::Tab, Modifiers::NONE);
    }
    assert_eq!(name(&u), "Width");
    press(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
    // Typing replaces the value; Up steps it and the field keeps the keyboard (egui's own arrow
    // focus moves are off on the panels).
    u.frame(vec![Event::Text("64".into())]);
    press(&mut u, Key::ArrowUp, Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().width, 65.0);
    assert!(crate::a11y::field_focused(&u.ctx), "still editing");
    press(&mut u, Key::Tab, Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().width, 65.0, "the edited width is kept");
    assert_eq!(name(&u), "Height");
    assert_eq!(region(&u), Region::Properties);
}

#[test]
fn arrows_and_enter_pick_a_toolbar_tool() {
    let (mut u, ..) = setup();
    f6(&mut u, true);
    f6(&mut u, true);
    assert_eq!((region(&u), name(&u)), (Region::Toolbar, "Move".to_string()));
    // Move, its flyout button, Frame, its flyout button, Rectangle.
    for _ in 0..4 {
        press(&mut u, Key::ArrowRight, Modifiers::NONE);
    }
    assert_eq!(name(&u), "Rectangle");
    press(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(u.app.session.tool.tool, ToolId::Rectangle);
    // Left wraps past the first control to the last; Home goes back to the first.
    press(&mut u, Key::Home, Modifiers::NONE);
    assert_eq!(name(&u), "Move");
    press(&mut u, Key::ArrowLeft, Modifiers::NONE);
    assert_ne!(name(&u), "Move");
    assert_eq!(region(&u), Region::Toolbar);
}

#[test]
fn escape_returns_to_the_canvas_where_shortcuts_and_tab_work_again() {
    let (mut u, a, b) = setup();
    f6(&mut u, true);
    f6(&mut u, true);
    assert_eq!(region(&u), Region::Toolbar);
    // A shortcut key while a toolbar button has the keyboard does nothing.
    press(&mut u, Key::R, Modifiers::NONE);
    assert_eq!(u.app.session.tool.tool, ToolId::Move);
    press(&mut u, Key::Escape, Modifiers::NONE);
    assert_eq!((region(&u), name(&u)), (Region::Canvas, "Canvas".to_string()));
    assert_eq!(u.app.session.selection(), vec![a], "leaving the toolbar doesn't deselect");
    // Tab on the canvas selects the next layer and keeps the keyboard there.
    press(&mut u, Key::Tab, Modifiers::NONE);
    assert_eq!(u.app.session.selection(), vec![b]);
    assert_eq!((region(&u), name(&u)), (Region::Canvas, "Canvas".to_string()), "Tab on the focused canvas keeps focus there");
    press(&mut u, Key::R, Modifiers::NONE);
    assert_eq!(u.app.session.tool.tool, ToolId::Rectangle);
}

#[test]
fn a_bare_tab_with_nothing_focused_selects_no_layer_and_moves_focus_into_the_window() {
    let (mut u, a, _) = setup();
    nothing_focused(&mut u);
    press(&mut u, Key::Tab, Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(u.app.session.selection(), vec![a], "the selection is unchanged");
    assert!(u.ctx.memory(|m| m.focused()).is_some(), "Tab focuses a stop in the window");
}

#[test]
fn tab_after_a_click_on_the_canvas_selects_the_next_layer_also_after_escape() {
    let (mut u, a, b) = setup();
    nothing_focused(&mut u);
    let at = u.app.to_screen(20.0, 15.0);
    click(&mut u, at);
    assert_eq!((name(&u), u.app.session.selection()), ("Canvas".to_string(), vec![a]));
    press(&mut u, Key::Tab, Modifiers::NONE);
    assert_eq!((name(&u), u.app.session.selection()), ("Canvas".to_string(), vec![b]));
    press(&mut u, Key::Escape, Modifiers::NONE);
    u.frame(vec![]);
    assert!(u.app.session.selection().is_empty());
    press(&mut u, Key::Tab, Modifiers::NONE);
    assert_eq!((name(&u), u.app.session.selection().len()), ("Canvas".to_string(), 1));
}

#[test]
fn a_click_on_a_panel_leaves_tab_to_pick_select() {
    let (mut u, a, b) = setup();
    press(&mut u, Key::F8, Modifiers::NONE);
    press(&mut u, Key::Tab, Modifiers::NONE);
    assert_eq!(u.app.picked(), Some(a));
    // Empty space below the layer rows.
    let at = pos2(u.app.canvas.rect.min.x - 100.0, 850.0);
    click(&mut u, at);
    press(&mut u, Key::Tab, Modifiers::NONE);
    assert_eq!((name(&u), u.app.picked()), ("Canvas".to_string(), Some(b)));
}

#[test]
fn an_opened_file_gives_its_canvas_the_keyboard_once_a_dialog_has_closed() {
    let (mut u, ..) = setup();
    assert_eq!(name(&u), "Canvas");
    nothing_focused(&mut u);
    u.app.ui.about = true;
    u.app.run("file.new", json!({}));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_ne!(name(&u), "Canvas", "About is open");
    u.app.ui.about = false;
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(name(&u), "Canvas");
}

#[test]
fn arrows_walk_the_layer_rows_and_the_keyboard_follows_the_selection() {
    let (mut u, a, b) = setup();
    f6(&mut u, true);
    assert_eq!((region(&u), name(&u)), (Region::Layers, "Rect A".to_string()));
    // B is listed above A.
    press(&mut u, Key::ArrowUp, Modifiers::NONE);
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(u.app.session.selection(), vec![b]);
    assert_eq!(name(&u), "Rect B");
    press(&mut u, Key::ArrowDown, Modifiers::SHIFT);
    u.frame(vec![]);
    let mut sel = u.app.session.selection();
    sel.sort();
    assert_eq!(sel, vec![a, b], "Shift extends");
    // Nothing moved on the canvas.
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().transform.translation().x, 0.0);
}

#[test]
fn a_menu_opened_from_the_keyboard_takes_it_and_escape_gives_it_back() {
    let (mut u, ..) = setup();
    f6(&mut u, false);
    for _ in 0..100 {
        if name(&u) == "Zoom" {
            break;
        }
        press(&mut u, Key::Tab, Modifiers::NONE);
    }
    assert_eq!(name(&u), "Zoom");
    press(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(name(&u), "Zoom in", "the menu's first item has the keyboard");
    press(&mut u, Key::Escape, Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(name(&u), "Zoom");
    assert_eq!(region(&u), Region::Properties, "closing the menu stays in the panel");
}

#[test]
fn a_pointer_press_ends_keyboard_mode() {
    let (mut u, ..) = setup();
    f6(&mut u, false);
    assert!(u.app.ui.nav.keyboard);
    let p = u.app.canvas.rect.center();
    u.button(p, true);
    u.button(p, false);
    assert!(!u.app.ui.nav.keyboard);
    assert_eq!(region(&u), Region::Canvas);
}

#[test]
fn tab_after_a_click_turns_keyboard_mode_on_and_a_click_into_a_field_leaves_it_off() {
    let (mut u, ..) = setup();
    f6(&mut u, true);
    f6(&mut u, true);
    assert_eq!(name(&u), "Move");
    let at = focused_at(&u);
    click(&mut u, at);
    assert!(!u.app.ui.nav.keyboard);
    press(&mut u, Key::Tab, Modifiers::NONE);
    assert!(u.app.ui.nav.keyboard, "Tab from a toolbar button");
    while region(&u) != Region::Properties {
        f6(&mut u, false);
    }
    for _ in 0..100 {
        if name(&u) == "Width" {
            break;
        }
        press(&mut u, Key::Tab, Modifiers::NONE);
    }
    assert_eq!(name(&u), "Width");
    let at = focused_at(&u);
    click(&mut u, at);
    u.frame(vec![Event::Text("64".into())]);
    assert!(u.ctx.text_edit_focused(), "the click opened the field's editor");
    assert!(!u.app.ui.nav.keyboard, "the app moved the keyboard into the editor, not a key");
    press(&mut u, Key::Tab, Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(name(&u), "Height");
    assert!(u.app.ui.nav.keyboard, "Tab from the field");
}

#[test]
fn focus_region_from_the_control_channel() {
    let (mut u, ..) = setup();
    let ctx = u.ctx.clone();
    crate::control::handle(&mut u.app, &ctx, "ui.set", &json!({"focusRegion": "layers"})).unwrap();
    u.frame(vec![]);
    let v = crate::control::handle(&mut u.app, &ctx, "ui.inspect", &json!({})).unwrap();
    assert_eq!(v["focus"]["region"], "layers");
    assert_eq!(v["focus"]["keyboard"], true);
    assert_eq!(v["focus"]["control"], "Rect A");
    assert!(crate::control::handle(&mut u.app, &ctx, "ui.set", &json!({"focusRegion": "nowhere"})).is_err());
}

#[test]
fn reduce_motion_turns_egui_animations_off() {
    let (mut u, ..) = setup();
    assert!(u.ctx.global_style().animation_time > 0.0);
    u.app.run("pref.reduceMotion", json!({"on": true}));
    u.frame(vec![]);
    assert_eq!(u.ctx.global_style().animation_time, 0.0);
    assert_eq!(u.app.inspect()["reduceMotion"], true);
}

#[test]
fn a_tool_flyout_opened_from_the_keyboard_picks_a_tool() {
    let (mut u, ..) = setup();
    f6(&mut u, true);
    f6(&mut u, true);
    // Move, its flyout button, Frame, its flyout button, Rectangle, the shape tools' button.
    for _ in 0..5 {
        press(&mut u, Key::ArrowRight, Modifiers::NONE);
    }
    assert_eq!(name(&u), "Shape tools");
    press(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(u.app.ui.tool_flyout, Some("shape"));
    assert_eq!(name(&u), "Rectangle", "the flyout's first tool has the keyboard");
    // egui moves the focus between a menu's items at the end of the frame.
    press(&mut u, Key::ArrowDown, Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(name(&u), "Line");
    press(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(u.app.session.tool.tool, ToolId::Line);
    assert_eq!(u.app.ui.tool_flyout, None);
    assert_eq!((region(&u), name(&u)), (Region::Toolbar, "Shape tools".to_string()), "back on the flyout's button");
    // Escape closes an open flyout and stays in the toolbar.
    press(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
    u.frame(vec![]);
    press(&mut u, Key::Escape, Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(u.app.ui.tool_flyout, None);
    assert_eq!((region(&u), name(&u)), (Region::Toolbar, "Shape tools".to_string()));
}

/// Every keyboard and naming path with the screen reader tree on: the node writers and the shared
/// state run under egui's context lock, and a nested context call there would deadlock (debug
/// builds turn it into a panic after 10 s, so this test fails instead of hanging).
#[test]
fn every_accessibility_path_runs_with_the_tree_on_without_nested_context_locks() {
    let (mut u, ..) = setup();
    u.ctx.enable_accesskit();
    u.app.run("pref.reduceMotion", json!({"on": true}));
    for _ in 0..5 {
        f6(&mut u, false);
        let out = u.frame_output(vec![]);
        assert!(out.platform_output.accesskit_update.is_some());
    }
    // Properties: Tab, a field edit, the zoom menu from the keyboard and back.
    while region(&u) != Region::Properties {
        f6(&mut u, false);
    }
    for _ in 0..100 {
        if name(&u) == "Zoom" {
            break;
        }
        press(&mut u, Key::Tab, Modifiers::NONE);
    }
    press(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(name(&u), "Zoom in");
    press(&mut u, Key::ArrowDown, Modifiers::NONE);
    press(&mut u, Key::Escape, Modifiers::NONE);
    u.frame(vec![]);
    // Toolbar: a flyout; layers: the arrows; the canvas; a pointer press.
    while region(&u) != Region::Toolbar {
        f6(&mut u, false);
    }
    press(&mut u, Key::End, Modifiers::NONE);
    press(&mut u, Key::Home, Modifiers::NONE);
    while region(&u) != Region::Layers {
        f6(&mut u, false);
    }
    press(&mut u, Key::ArrowUp, Modifiers::NONE);
    u.frame(vec![]);
    press(&mut u, Key::Escape, Modifiers::NONE);
    assert_eq!(region(&u), Region::Canvas);
    let p = u.app.canvas.rect.center();
    u.button(p, true);
    u.button(p, false);
    let out = u.frame_output(vec![]);
    assert!(out.platform_output.accesskit_update.is_some());
}

#[test]
fn the_align_buttons_are_off_for_a_layer_alone_on_the_page() {
    let (mut u, a, b) = setup();
    let align_left = |nodes: &[Node]| {
        nodes.iter().find(|n| n.label().is_some_and(|l| l.starts_with("Align left"))).map(Node::is_disabled).expect("the Align left button")
    };
    assert!(align_left(&tree(&mut u)), "Rect A alone on the page: nothing to align to");
    u.app.run("select.set", json!({"ids": [a, b]}));
    assert!(!align_left(&tree(&mut u)), "two layers align to each other");
    let f = id(u.app.session.execute("frame.create", &json!({"x": 300, "y": 0, "width": 100, "height": 100})).unwrap());
    let inner = id(u.app.session.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 10, "height": 10, "parent": f})).unwrap());
    u.app.run("select.set", json!({"ids": [inner]}));
    assert!(!align_left(&tree(&mut u)), "one in a frame aligns to it");
}

#[test]
fn shift_with_an_align_button_aligns_each_layer_to_its_own_frame() {
    let (mut u, ..) = setup();
    let mut make = |cmd: &str, p: serde_json::Value| id(u.app.session.execute(cmd, &p).unwrap());
    let (fa, fb) = (
        make("frame.create", json!({"x": 300, "y": 0, "width": 100, "height": 100})),
        make("frame.create", json!({"x": 500, "y": 50, "width": 100, "height": 100})),
    );
    let a = make("shape.rectangle", json!({"x": 40, "y": 10, "width": 10, "height": 10, "parent": fa}));
    let b = make("shape.rectangle", json!({"x": 70, "y": 10, "width": 10, "height": 10, "parent": fb}));
    u.app.run("select.set", json!({"ids": [a, b]}));
    let nodes = tree(&mut u);
    let r = nodes.iter().find(|n| n.label().is_some_and(|l| l.starts_with("Align left"))).and_then(Node::bounds).expect("the Align left button");
    let at = pos2(((r.x0 + r.x1) / 2.0) as f32, ((r.y0 + r.y1) / 2.0) as f32);
    for pressed in [true, false] {
        let press = Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::SHIFT };
        u.frame_with(vec![Event::PointerMoved(at), press], Modifiers::SHIFT);
    }
    u.frame(vec![]);
    let x0 = |u: &Ui, n| u.app.session.doc().unwrap().world_bounds(n).unwrap().x0;
    assert_eq!((x0(&u, a), x0(&u, b)), (x0(&u, fa), x0(&u, fb)), "each at its own frame's left edge");
}

/// Asserts side-panel and Pages edges are not focusable, and Tab never stops on the
/// side-panel edges.
#[test]
fn the_custom_panel_edges_never_enter_the_keyboard_or_focus_order() {
    // FigCraft's panels are fixed, so egui makes no `panel.__resize` widgets; the draggable edges
    // are `Id::unique(("panel_edge", ...))`. They sense the pointer but must not be focusable, or
    // Tab/F6 would stop on an unnamed control.
    let (mut u, _, _) = setup();
    let (left, right) = (egui::Id::unique(("panel_edge", "left")), egui::Id::unique(("panel_edge", "right")));
    // The Pages list's edge has the same contract as the side panels' edges.
    let pages = egui::Id::unique("pages_edge");
    for f in [left, right, pages] {
        let focusable = u.ctx.viewport(|v| v.prev_pass.widgets.get(f).map(|w| w.sense.is_focusable()));
        assert_eq!(focusable, Some(false), "the panel/pages edge still senses clicks/drags but is not focusable");
    }
    let mut seen = Vec::new();
    for back in [false, true] {
        f6(&mut u, back);
        for _ in 0..30 {
            press(&mut u, Key::Tab, Modifiers::NONE);
            if let Some(id) = u.ctx.memory(|m| m.focused()) {
                seen.push(id);
            }
        }
    }
    assert!(!seen.contains(&left) && !seen.contains(&right), "Tab never stops on a panel edge: {seen:?}");
}

#[test]
fn a_mixed_checkbox_is_announced_as_mixed_and_a_checked_one_as_true() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        crate::widgets::checkbox_tri(ui, None, "Mixed one");
        crate::widgets::checkbox_tri(ui, Some(true), "Checked one");
        crate::widgets::checkbox_tri(ui, Some(false), "Plain one");
    });
    out.textures_delta.clear();
    let nodes: Vec<Node> = out.platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect();
    assert_eq!(find(&nodes, Role::CheckBox, "Mixed one").toggled(), Some(Toggled::Mixed));
    assert_eq!(find(&nodes, Role::CheckBox, "Checked one").toggled(), Some(Toggled::True));
    assert_eq!(find(&nodes, Role::CheckBox, "Plain one").toggled(), Some(Toggled::False));
}

/// Runs one headless frame of a lone tri-state checkbox; returns whether it was clicked.
fn tri_frame(ctx: &egui::Context, state: Option<bool>, events: Vec<Event>) -> bool {
    let mut clicked = false;
    let input = egui::RawInput { events, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        clicked = crate::widgets::checkbox_tri(ui, state, "Keyed one");
    });
    out.textures_delta.clear();
    clicked
}

fn key(key: Key, pressed: bool) -> Event {
    Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }
}

#[test]
fn a_checkbox_is_keyboard_operable_tab_to_it_then_space_or_enter_toggles_it() {
    for activate in [Key::Space, Key::Enter] {
        let ctx = egui::Context::default();
        tri_frame(&ctx, Some(false), vec![]);
        tri_frame(&ctx, Some(false), vec![key(Key::Tab, true), key(Key::Tab, false)]);
        assert!(ctx.memory(|m| m.focused()).is_some(), "Tab focuses the checkbox");
        tri_frame(&ctx, Some(false), vec![]);
        let clicked = tri_frame(&ctx, Some(false), vec![key(activate, true), key(activate, false)]);
        assert!(clicked, "{activate:?} on the focused checkbox toggles it");
    }
}

/// The marks (paths, meshes, segments) painted inside the 14-point box of a lone checkbox.
fn box_marks(state: Option<bool>) -> Vec<egui::Rect> {
    fn walk(s: &egui::Shape, out: &mut Vec<egui::Rect>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            egui::Shape::Path(_) | egui::Shape::Mesh(_) | egui::Shape::LineSegment { .. } => out.push(s.visual_bounding_rect()),
            _ => {}
        }
    }
    let ctx = egui::Context::default();
    let mut out = Vec::new();
    for _ in 0..2 {
        let mut o = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::widgets::checkbox_tri(ui, state, "Painted one");
        });
        o.textures_delta.clear();
        out.clear();
        o.shapes.iter().for_each(|c| walk(&c.shape, &mut out));
    }
    out
}

#[test]
fn a_mixed_checkbox_paints_a_dash_and_a_checked_one_a_tick() {
    // Icon::Minus is one flat bar; Icon::Check is a taller path.
    let mixed = box_marks(None);
    assert!(mixed.iter().any(|r| r.width() >= 5.0 && r.height() <= 2.5), "a flat dash is painted for the mixed state: {mixed:?}");
    let checked = box_marks(Some(true));
    assert!(checked.iter().any(|r| r.width() >= 5.0 && r.height() > 3.5), "a tick is painted for the checked state: {checked:?}");
    assert!(!checked.iter().any(|r| r.width() >= 5.0 && r.height() <= 2.5), "no dash on a checked box: {checked:?}");
    assert!(box_marks(Some(false)).is_empty(), "an empty box paints no mark");
}

#[test]
fn the_mask_button_is_a_toggle_pressed_while_it_releases_masks() {
    // #3234: the Design panel's mask button reads Use as mask, unpressed; with only masks selected
    // it reads Release mask, pressed, with the Use as mask key, and that key takes them all off.
    let (mut u, a, b) = setup();
    let nodes = tree(&mut u);
    let off = find(&nodes, Role::Button, "Use as mask");
    assert_eq!(off.toggled(), Some(Toggled::False));
    for i in [a, b] {
        u.app.session.execute("object.mask", &json!({"ids": [i]})).unwrap();
    }
    u.app.session.execute("select.set", &json!({"ids": [a, b]})).unwrap();
    let nodes = tree(&mut u);
    let on = find(&nodes, Role::Button, "Release mask");
    assert_eq!(on.toggled(), Some(Toggled::True));
    // The key as the tooltip shows it on this platform (modifier glyphs on macOS).
    let key = crate::shortcuts::shortcut("object.mask").map(|k| figcraft_engine::keymap::display(k, crate::shortcuts::platform()));
    assert_eq!(on.keyboard_shortcut(), key.as_deref());
    let page = u.app.session.page().unwrap();
    let before = u.app.session.doc().unwrap().node(page).unwrap().children.clone();
    crate::shortcuts::run_binding(&mut u.app, "object.mask");
    let doc = u.app.session.doc().unwrap();
    assert!(!doc.node(a).unwrap().is_mask && !doc.node(b).unwrap().is_mask);
    assert_eq!(doc.node(page).unwrap().children, before, "released in place, not grouped");
    let nodes = tree(&mut u);
    assert_eq!(find(&nodes, Role::Button, "Use as mask").toggled(), Some(Toggled::False));
}

/// With enhanced contrast in either theme, the pressed mask button (a mask selected on the canvas,
/// the keyboard elsewhere) is outlined 3:1 apart from the panel, not only filled a shade off it.
#[test]
fn the_pressed_mask_button_is_outlined_with_enhanced_contrast() {
    let c = |x: egui::Color32| figcraft_color::Color::new(f32::from(x.r()) / 255.0, f32::from(x.g()) / 255.0, f32::from(x.b()) / 255.0, 1.0);
    for theme in ["view.themeLight", "view.themeDark"] {
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap()["id"].clone();
        s.execute("object.mask", &json!({"ids": [r]})).unwrap();
        s.execute("select.set", &json!({"ids": [r]})).unwrap();
        s.execute(theme, &json!({})).unwrap();
        s.prefs.enhanced_contrast = true;
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.frame(vec![]);
        let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
        let t = crate::theme::Tokens::get(&u.ctx);
        assert!(t.contrast);
        let pressed: Vec<egui::Rect> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(x) if x.fill == t.pressed => Some(x.rect),
                _ => None,
            })
            .collect();
        let edge = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Rect(x) if x.fill == egui::Color32::TRANSPARENT && x.stroke.width > 0.0 && pressed.contains(&x.rect) => {
                    Some(x.stroke.color)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{theme}: the pressed mask button is outlined"));
        let ratio = c(edge).contrast(c(t.panel));
        assert!(ratio >= 3.0, "{theme}: its outline {edge:?} on the panel is {ratio:.2}:1");
    }
}

/// Every text drawn on a highlighted (hovered or keyboard) row of the frame that gave `out`, and the
/// row's fill.
fn texts_on_lit_rows(out: &egui::FullOutput, lit: egui::Color32) -> Vec<(String, egui::Color32)> {
    let shapes = crate::live_tests::flat(&out.shapes);
    let rows: Vec<egui::Rect> = shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(r) if r.fill == lit => Some(r.rect),
            _ => None,
        })
        .collect();
    shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if rows.iter().any(|r| r.contains(t.visual_bounding_rect().center())) => {
                Some((t.galley.text().to_string(), t.galley.job.sections.first().map_or(t.fallback_color, |s| s.format.color)))
            }
            _ => None,
        })
        .collect()
}

/// With enhanced contrast, a tool flyout's row highlighted by the keyboard or under the pointer
/// keeps its name and its shortcut readable (4.5:1) on the highlight.
#[test]
fn a_tool_flyouts_highlighted_row_keeps_its_shortcut_readable_with_enhanced_contrast() {
    let (mut u, ..) = setup();
    u.app.session.prefs.enhanced_contrast = true;
    u.frame(vec![]);
    f6(&mut u, true);
    f6(&mut u, true);
    for _ in 0..5 {
        press(&mut u, Key::ArrowRight, Modifiers::NONE);
    }
    press(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(name(&u), "Rectangle", "the flyout's first tool has the keyboard");
    // Past the flyout's fade-in.
    for _ in 0..30 {
        u.frame(vec![]);
    }
    let t = crate::theme::Tokens::get(&u.ctx);
    assert!(t.contrast);
    let c = |x: egui::Color32| figcraft_color::Color::new(f32::from(x.r()) / 255.0, f32::from(x.g()) / 255.0, f32::from(x.b()) / 255.0, 1.0);
    let readable = |out: &egui::FullOutput, how: &str| {
        let texts = texts_on_lit_rows(out, t.menu_hover);
        assert!(texts.len() >= 2, "{how}: a highlighted row with its name and shortcut: {texts:?}");
        for (text, color) in texts {
            let ratio = c(color).contrast(c(t.menu_hover));
            assert!(ratio >= 4.5, "{how}: {text:?} in {color:?} on the highlight is {ratio:.2}:1");
        }
    };
    readable(&u.frame_output(vec![]), "keyboard");
    // The pointer on another row: that one is highlighted.
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let line = out
        .platform_output
        .accesskit_update
        .as_ref()
        .and_then(|up| up.nodes.iter().find(|(_, n)| n.label() == Some("Line")).and_then(|(_, n)| n.bounds()))
        .expect("the Line row");
    let at = pos2(((line.x0 + line.x1) / 2.0) as f32, ((line.y0 + line.y1) / 2.0) as f32);
    for _ in 0..30 {
        u.frame(vec![Event::PointerMoved(at)]);
    }
    readable(&u.frame_output(vec![Event::PointerMoved(at)]), "pointer");
}
