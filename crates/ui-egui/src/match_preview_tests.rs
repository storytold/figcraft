//! Holding Shift on Select matching previews its layers: the canvas outlines the set the command
//! then selects, from the Edit menu's row and from the Actions palette's highlighted row, and the
//! outlines go when Shift is released.

use egui::{Event, Modifiers, Pos2, Rect, Shape};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, texts};

fn rect(s: &mut Session, name: &str, x: i32) -> NodeId {
    let v = s.execute("node.create", &json!({"type": "rectangle", "x": x, "y": 0, "width": 40, "height": 20, "name": name})).unwrap();
    NodeId(v["id"].as_u64().unwrap())
}

/// Two layers named "Card" and one "Other", the first "Card" selected.
fn scene() -> (Ui, [NodeId; 3]) {
    let mut s = Session::new();
    let ids = [rect(&mut s, "Card", 0), rect(&mut s, "Card", 100), rect(&mut s, "Other", 200)];
    s.execute("select.set", &json!({"ids": [ids[0]]})).unwrap();
    (Ui::new(s), ids)
}

/// One frame with `modifiers` held, and what it painted.
fn painted(u: &mut Ui, events: Vec<Event>, modifiers: Modifiers) -> Vec<Shape> {
    flat(&u.frame_with(events, modifiers).shapes)
}

/// Whether a hover-weight outline runs around `id` on screen.
pub(crate) fn outlined(u: &Ui, shapes: &[Shape], id: NodeId) -> bool {
    let b = u.app.session.doc().unwrap().world_bounds(id).unwrap();
    let want = Rect::from_two_pos(u.app.to_screen(b.x0, b.y0), u.app.to_screen(b.x1, b.y1));
    shapes.iter().any(|s| match s {
        Shape::Path(p) if p.stroke.width == 1.5 => {
            let got = Rect::from_points(&p.points);
            (got.min - want.min).length() < 2.0 && (got.max - want.max).length() < 2.0
        }
        _ => false,
    })
}

/// The middle of the text `label` inside `area`.
fn label_in(shapes: &[Shape], label: &str, area: Rect) -> Pos2 {
    texts(shapes)
        .into_iter()
        .map(|(t, p, size)| (t, p + size / 2.0))
        .find(|(t, c)| t == label && area.contains(*c))
        .unwrap_or_else(|| panic!("no {label:?} in {area:?}"))
        .1
}

/// The set the command selects; the preview must outline exactly these.
fn matches(u: &Ui) -> Vec<NodeId> {
    let ds = u.app.session.ds().unwrap();
    figcraft_engine::cmd::edit::matching_layers(&ds.doc, ds.page, &ds.selection)
}

#[test]
fn shift_on_the_edit_menu_row_outlines_what_it_then_selects() {
    let (mut u, [a, b, other]) = scene();
    let want = matches(&u);
    assert_eq!(want, vec![a, b], "the two Cards match, Other doesn't");
    u.app.ui.main_menu = true;
    // A new menu sizes itself unseen on its first frame.
    painted(&mut u, vec![Event::PointerMoved(Pos2::new(900.0, 700.0))], Modifiers::NONE);
    let shapes = painted(&mut u, vec![], Modifiers::NONE);
    let menu = u.ctx.memory(|m| m.area_rect(crate::menus::main_menu_id())).expect("the main menu shows");
    let edit = label_in(&shapes, "Edit", menu);
    painted(&mut u, vec![Event::PointerMoved(edit)], Modifiers::NONE);
    painted(&mut u, vec![], Modifiers::NONE);
    let shapes = painted(&mut u, vec![], Modifiers::NONE);
    let row = label_in(&shapes, "Select matching layers", Rect::EVERYTHING);
    let shapes = painted(&mut u, vec![Event::PointerMoved(row)], Modifiers::NONE);
    assert!(!outlined(&u, &shapes, b), "no preview without Shift");

    painted(&mut u, vec![], Modifiers::SHIFT);
    let shapes = painted(&mut u, vec![], Modifiers::SHIFT);
    assert!(outlined(&u, &shapes, b), "Shift on the row outlines the other match");
    assert!(!outlined(&u, &shapes, other), "a layer that doesn't match stays as it was");
    assert_eq!(u.app.session.selection(), vec![a], "previewing selects nothing");

    painted(&mut u, vec![], Modifiers::NONE);
    let shapes = painted(&mut u, vec![], Modifiers::NONE);
    assert!(!outlined(&u, &shapes, b), "releasing Shift ends the preview");

    let press = |pressed| Event::PointerButton { pos: row, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    painted(&mut u, vec![press(true)], Modifiers::NONE);
    painted(&mut u, vec![press(false)], Modifiers::NONE);
    assert_eq!(u.app.session.selection(), want, "the command selects exactly the previewed set");
}

#[test]
fn shift_on_the_palettes_pending_action_outlines_its_matches() {
    let (mut u, [a, b, other]) = scene();
    crate::menus::set_palette(&mut u.app.ui, true);
    u.frame(vec![]);
    u.frame(vec![Event::Text("Select matching".into())]);
    let q = u.app.ui.palette.clone().unwrap();
    let rows = crate::menus::palette_sections(&u.app, &q, crate::menus::PaletteTab::All);
    let first = rows.iter().flat_map(|(_, r)| r).next().map(|r| r.key.clone());
    assert_eq!(first.as_deref(), Some("command:select.matching"), "the search puts the action first");

    painted(&mut u, vec![], Modifiers::SHIFT);
    let shapes = painted(&mut u, vec![], Modifiers::SHIFT);
    assert!(outlined(&u, &shapes, b) && !outlined(&u, &shapes, other), "Shift on the pending action outlines its matches only");
    assert_eq!(u.app.session.selection(), vec![a], "previewing selects nothing");

    painted(&mut u, vec![], Modifiers::NONE);
    let shapes = painted(&mut u, vec![], Modifiers::NONE);
    assert!(!outlined(&u, &shapes, b), "releasing Shift ends the preview");

    // Another pending action previews nothing.
    u.app.ui.palette = Some("zoom in".into());
    painted(&mut u, vec![], Modifiers::SHIFT);
    let shapes = painted(&mut u, vec![], Modifiers::SHIFT);
    assert!(!outlined(&u, &shapes, b), "only Select matching previews");
}

fn press_q(u: &mut Ui) {
    let q = |pressed| Event::Key { key: egui::Key::Q, physical_key: Some(egui::Key::Q), pressed, repeat: false, modifiers: Modifiers::NONE };
    u.frame(vec![q(true), q(false)]);
    u.frame(vec![]);
}

#[test]
fn q_on_a_layer_in_a_variant_selects_its_matches_and_stays_the_stickys_key_on_boards() {
    // Another test may move Q's command to other keys for a while: wait for the default keys.
    let _keys = crate::shortcuts_tests::user_keys();
    let mut s = Session::new();
    let mut variants = Vec::new();
    let mut bgs = Vec::new();
    for (k, name) in ["Size=S", "Size=L"].into_iter().enumerate() {
        let f = s.execute("frame.create", &json!({"x": k * 200, "y": 0, "width": 120, "height": 40, "name": name})).unwrap();
        let f = NodeId(f["id"].as_u64().unwrap());
        let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 120, "height": 40, "parent": f, "props": {"name": "Bg"}})).unwrap();
        bgs.push(NodeId(r["id"].as_u64().unwrap()));
        let c = s.execute("component.create", &json!({"ids": [f]})).unwrap();
        variants.push(NodeId(c["id"].as_u64().unwrap()));
    }
    s.execute("component.combineVariants", &json!({"ids": variants})).unwrap();
    s.execute("select.set", &json!({"ids": [bgs[0]]})).unwrap();
    let mut u = Ui::new(s);
    let tool = u.app.session.tool.tool;

    press_q(&mut u);
    assert_eq!(u.app.session.selection(), bgs, "Q selected the Bg of every variant");
    assert_eq!(u.app.session.tool.tool, tool, "and picked no tool");
    u.app.run("node.set", json!({"props": {"opacity": 0.5}}));
    let doc = u.app.session.doc().unwrap();
    assert!(bgs.iter().all(|b| doc.node(*b).unwrap().opacity == 0.5), "one edit reached both");

    u.app.run("file.newBoard", json!({}));
    u.frame(vec![]);
    press_q(&mut u);
    assert_eq!(u.app.session.tool.tool, figcraft_engine::ToolId::Sticky, "on a board Q is still the sticky tool");
}
