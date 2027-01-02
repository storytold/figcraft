//! The window comparing two versions, driven headless (the harness is `present_tests`'): it opens
//! from a version's menu in the version history panel with both versions and the property
//! changes, follows a version picked in its pickers, switches to overlay, closes with Escape, and
//! closes when a version it compares is deleted. A frame or page only one version has is drawn
//! beside an empty side that says so.

use egui::accesskit::Role;
use egui::{Key, Pos2, pos2};
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::present_tests::{Ui, id};

/// Every shape painted in a frame, groups flattened, in paint order.
fn shapes(u: &mut Ui) -> Vec<egui::Shape> {
    fn walk(shape: egui::Shape, into: &mut Vec<egui::Shape>) {
        match shape {
            egui::Shape::Vec(v) => v.into_iter().for_each(|s| walk(s, into)),
            s => into.push(s),
        }
    }
    let mut out = Vec::new();
    u.frame_output(vec![]).shapes.into_iter().for_each(|c| walk(c.shape, &mut out));
    out
}

/// Every text painted in a frame.
fn texts(u: &mut Ui) -> Vec<String> {
    shapes(u)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some(t.galley.text().to_string()),
            _ => None,
        })
        .collect()
}

/// The middle of the last-painted (topmost) text `s` (a menu item's check mark aside).
fn text_at(u: &mut Ui, s: &str) -> Pos2 {
    let found = shapes(u).into_iter().rev().find_map(|sh| match sh {
        egui::Shape::Text(t) if t.galley.text().trim_start_matches('✓').trim() == s => {
            Some(egui::Rect::from_min_size(t.pos, t.galley.size()).center())
        }
        _ => None,
    });
    found.unwrap_or_else(|| panic!("no {s:?} painted: {:?}", texts(u)))
}

fn click(u: &mut Ui, at: Pos2) {
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
}

/// The middle of the dropdown showing `value`.
fn combo(u: &mut Ui, value: &str) -> Pos2 {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let n = nodes.iter().map(|(_, n)| n).find(|n| n.role() == Role::ComboBox && n.value() == Some(value));
    let b = n.and_then(|n| n.bounds()).unwrap_or_else(|| panic!("no dropdown showing {value:?}"));
    pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

/// The window's state as `ui.inspect` reports it.
fn state(u: &Ui) -> Value {
    u.app.inspect()["versionCompare"].clone()
}

/// A frame holding a red "Button", saved as "One"; then blue, saved as "Two"; then wider.
fn setup() -> (Ui, Value, Value) {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 200, "name": "Screen"})).unwrap());
    let rect = json!({"x": 20, "y": 20, "width": 50, "height": 50, "parent": f, "props": {"name": "Button", "fill": "#FF0000"}});
    let r = id(&s.execute("shape.rectangle", &rect).unwrap());
    let one = s.execute("file.saveVersion", &json!({"name": "One"})).unwrap()["id"].clone();
    s.execute("node.set", &json!({"id": r, "props": {"fill": "#0000FF"}})).unwrap();
    let two = s.execute("file.saveVersion", &json!({"name": "Two"})).unwrap()["id"].clone();
    s.execute("node.set", &json!({"id": r, "props": {"width": 80}})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    (u, one, two)
}

#[test]
fn compare_from_the_history_panel_then_pick_versions_and_overlay() {
    let (mut u, one, two) = setup();
    crate::versions::open(&mut u.app);
    u.frames(2, Vec::new);
    // Version Two's More menu → Compare with previous version: One → Two.
    let more = u.ctx.read_response(egui::Id::unique(("version_more", two.as_str().unwrap()))).expect("Two's More button").rect;
    click(&mut u, more.center());
    let item = text_at(&mut u, "Compare with previous version");
    click(&mut u, item);
    u.frame(vec![]);
    let st = state(&u);
    assert_eq!((&st["from"], &st["to"], &st["mode"]), (&one, &two, &json!("sideBySide")));
    let shown = texts(&mut u);
    assert!(shown.iter().any(|t| t == "One") && shown.iter().any(|t| t == "Two"), "both versions are labelled: {shown:?}");
    assert!(shown.iter().any(|t| t.starts_with("fill ") && t.contains('→')), "the fill change is listed: {shown:?}");
    assert!(!shown.iter().any(|t| t.starts_with("width ")), "the later width change isn't in these versions");

    // The To picker: the current file instead lists the width change too.
    let to = combo(&mut u, "Two");
    click(&mut u, to);
    let current = text_at(&mut u, "Current version");
    click(&mut u, current);
    u.frame(vec![]);
    assert_eq!((&state(&u)["from"], &state(&u)["to"]), (&one, &Value::Null));
    let shown = texts(&mut u);
    assert!(shown.iter().any(|t| t.starts_with("width ") && t.contains('→')), "{shown:?}");

    // The From picker takes a saved version: Two → current has the width change but not the fill.
    let from = combo(&mut u, "One");
    click(&mut u, from);
    let pick = text_at(&mut u, "Two");
    click(&mut u, pick);
    u.frame(vec![]);
    assert_eq!(state(&u)["from"], two);
    let shown = texts(&mut u);
    assert!(!shown.iter().any(|t| t.starts_with("fill ")), "{shown:?}");

    // Overlay, then Escape closes the window.
    let overlay = text_at(&mut u, "Overlay");
    click(&mut u, overlay);
    assert_eq!(state(&u)["mode"], "overlay");
    u.key(pos2(700.0, 450.0), Key::Escape);
    u.frame(vec![]);
    assert!(u.app.ui.version_compare.is_none());
}

/// The window shows a version's rendering (a texture) and the empty side's note.
fn draws_one_side_and_a_note(u: &mut Ui, missing: &str) {
    u.frames(2, Vec::new);
    let painted = shapes(u);
    let note = format!("Not in “{missing}”");
    let texts: Vec<String> =
        painted.iter().filter_map(|s| if let egui::Shape::Text(t) = s { Some(t.galley.text().to_string()) } else { None }).collect();
    assert!(texts.contains(&note), "the empty side says so: {texts:?}");
    assert!(!texts.iter().any(|t| t == "No layer changes to show."), "{texts:?}");
    let image = |s: &egui::Shape| matches!(s, egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default());
    assert!(painted.iter().any(image), "the side that has it is drawn");
}

#[test]
fn a_frame_only_one_version_has_is_drawn_beside_an_empty_side() {
    let (mut u, ..) = setup();
    let three = u.run("file.saveVersion", json!({"name": "Three"}))["id"].clone();
    u.run("frame.create", json!({"x": 400, "y": 0, "width": 120, "height": 80, "name": "Card"}));
    u.run("version.compare", json!({"from": three, "show": true}));
    draws_one_side_and_a_note(&mut u, "Three");
    // The other way round (the frame removed), overlaid: still Three is the side without it.
    u.run("version.compare", json!({"from": "current", "to": three, "show": true}));
    if let Some(v) = u.app.ui.version_compare.as_mut() {
        v.mode = crate::dev_compare::Mode::Overlay;
    }
    draws_one_side_and_a_note(&mut u, "Three");
}

#[test]
fn a_page_only_one_version_has_shows_as_a_whole() {
    let (mut u, ..) = setup();
    let three = u.run("file.saveVersion", json!({"name": "Three"}))["id"].clone();
    u.run("page.add", json!({"name": "Extra"}));
    u.run("shape.rectangle", json!({"x": 0, "y": 0, "width": 60, "height": 60, "props": {"name": "Tile", "fill": "#00FF00"}}));
    u.run("version.compare", json!({"from": three, "show": true}));
    u.frames(2, Vec::new);
    // Click the added page in the list of changes: its whole page shows against the empty side.
    let page = text_at(&mut u, "Extra");
    click(&mut u, page);
    draws_one_side_and_a_note(&mut u, "Three");
}

#[test]
fn compare_window_closes_when_its_version_is_deleted() {
    let (mut u, one, _) = setup();
    u.run("version.compare", json!({"from": one, "show": true}));
    u.frames(2, Vec::new);
    assert!(u.app.ui.version_compare.is_some());
    u.run("version.delete", json!({"id": one}));
    u.frames(2, Vec::new);
    assert!(u.app.ui.version_compare.is_none());
}

#[test]
fn the_version_menu_branches_from_the_chosen_snapshot() {
    let (mut u, one, _) = setup();
    crate::versions::open(&mut u.app);
    u.ctx.enable_accesskit();
    u.frames(2, Vec::new);
    let more = egui::Id::unique(("version_more", one.as_str().unwrap()));
    u.ctx.memory_mut(|m| m.request_focus(more));
    u.frame(vec![]);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "More actions for One");
    u.key(pos2(0.0, 0.0), Key::Enter);
    u.frame(vec![]);
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let label = "Create branch from this version";
    assert!(nodes.iter().any(|(_, n)| n.role() == Role::MenuItem && n.label() == Some(label)));
    let item = text_at(&mut u, label);
    click(&mut u, item);
    let ds = u.app.session.ds().unwrap();
    assert!(ds.branch_of.is_some());
    let button = ds.doc.nodes().find(|n| n.name == "Button").unwrap();
    assert_eq!(button.fills[0].solid_color().unwrap().to_hex(), "FF0000");
    assert_ne!(u.app.session.docs[0].doc.node(button.id).unwrap().fills, button.fills);
}
