//! Dev Mode in the UI, the tail: the compare view compares with a saved version picked at its
//! bottom, and falls back when that version goes away.

use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::dev_compare::CompareView;
use crate::present_tests::{Ui, id};

#[test]
fn compare_view_compares_with_a_saved_version() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400, "name": "Login"})).unwrap());
    let r = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 300, "width": 120, "height": 40, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.frame(vec![]);
    // Neither ready for dev nor any version: nothing to compare with, the view doesn't stay.
    u.app.ui.dev.compare = Some(CompareView::new(f, None));
    u.frames(2, Vec::new);
    assert!(u.app.ui.dev.compare.is_none());
    let v = u.run("file.saveVersion", json!({"name": "Kickoff"}));
    let v = v["id"].as_str().unwrap().to_string();
    u.run("node.set", json!({"id": r, "props": {"width": 160}}));
    u.run("dev.compare", json!({"id": f, "version": v, "show": true}));
    u.frames(2, Vec::new);
    assert_eq!(u.app.inspect()["devCompare"]["version"], json!(v));
    // Opened without one, a layer that isn't ready compares with the newest version.
    u.app.ui.dev.compare = Some(CompareView::new(f, None));
    u.frames(2, Vec::new);
    assert_eq!(u.app.inspect()["devCompare"]["version"], json!(v));
    // Ready for dev: the snapshot from when it was marked is there too, and a deleted version
    // falls back to it.
    u.run("node.set", json!({"id": f, "props": {"devStatus": "readyForDev"}}));
    u.run("node.set", json!({"id": r, "props": {"height": 48}}));
    u.run("version.delete", json!({"id": v}));
    u.frames(2, Vec::new);
    assert_eq!(u.app.inspect()["devCompare"]["version"], json!(null));
    assert!(u.app.ui.dev.compare.is_some());
}

#[test]
fn dev_mode_keys_refuse_design_edits_and_say_why() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400, "name": "Login"})).unwrap());
    let r = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 30, "width": 120, "height": 40, "parent": f})).unwrap());
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.frame(vec![]);
    let at = egui::pos2(700.0, 450.0);
    let x = |u: &Ui| u.app.session.doc().unwrap().node(r).map(|n| n.transform.as_coeffs()[4]);
    for key in [egui::Key::Delete, egui::Key::ArrowRight, egui::Key::Num5, egui::Key::R] {
        u.key(at, key);
    }
    assert!(u.app.session.doc().unwrap().contains(r), "not deleted");
    assert_eq!(x(&u), Some(20.0), "not nudged");
    assert_eq!(u.app.session.doc().unwrap().node(r).map(|n| n.opacity), Some(1.0), "opacity kept");
    assert_eq!(u.app.session.tool.tool, figcraft_engine::tools::ToolId::Move, "no drawing tool");
    assert!(u.app.ui.toast.as_ref().is_some_and(|(m, _)| m.contains("Shift+D")));
    // In the design the same keys edit.
    u.app.ui.right_tab = crate::RightTab::Design;
    u.frame(vec![]);
    u.key(at, egui::Key::ArrowRight);
    assert_eq!(x(&u), Some(21.0));
}

#[test]
fn read_only_plugins_run_from_the_inspect_tab_show_their_panel() {
    use base64::Engine as _;
    let wasm = base64::engine::general_purpose::STANDARD.encode(crate::plugin_panel_tests::panel_module());
    let manifest = json!({"id": "org.test.inspect", "name": "Inspect panel", "main": "p.wasm", "api": 2, "permissions": {"access": "read"}});
    let mut s = Session::new();
    s.execute("plugin.import", &json!({"manifest": manifest, "wasm": wasm})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.frame(vec![]);
    // What the Inspect tab's Plugins row runs.
    crate::plugins_ui::start(&mut u.app, "org.test.inspect", "run");
    u.frame(vec![]);
    assert_eq!(u.app.session.plugins.panels.len(), 1, "its panel shows");
    // Its callbacks only read: the button that would draw is refused and the design stays.
    let layers = |u: &Ui| u.app.session.doc().unwrap().ids().count();
    let before = layers(&u);
    assert!(u.app.session.execute("plugin.event", &json!({"id": "org.test.inspect", "control": "go"})).is_err());
    assert_eq!(layers(&u), before);
}

/// A clipboard holding only text.
struct TextClip(String);

impl crate::Services for TextClip {
    fn clipboard_get_text(&mut self) -> Option<String> {
        Some(self.0.clone())
    }
}

#[test]
fn dev_mode_pastes_only_a_comments_link() {
    let mut s = Session::new();
    let c = s.execute("comment.add", &json!({"x": 10, "y": 10, "text": "Check the spacing"})).unwrap()["id"].as_u64().unwrap();
    let layers = |app: &crate::FigApp| app.session.doc().unwrap().node(app.session.page().unwrap()).unwrap().children.len();
    let mut app = crate::FigApp::new(s, Box::new(TextClip("Pasted words".into())));
    app.ui.right_tab = crate::RightTab::Inspect;
    crate::menus::paste(&mut app, None, None);
    assert_eq!(layers(&app), 0, "text doesn't paste into the design in Dev Mode");
    app.services = Box::new(TextClip(format!("figcraft://comment/{c}")));
    crate::menus::paste(&mut app, None, None);
    assert_eq!(app.ui.comments.open, Some(c), "the link opens its thread");
}

#[test]
fn dev_mode_layers_panel_selects_and_expands_but_edits_nothing() {
    use egui::{Event, Pos2};
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400, "name": "Login"})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 30, "width": 120, "height": 40, "parent": f})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 120, "height": 40, "parent": f})).unwrap());
    s.execute("select.none", &json!({})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.app.ui.expanded.insert(f);
    u.frame(vec![]);
    let order = |u: &crate::layers_drag_tests::Ui| u.app.session.doc().unwrap().node(f).unwrap().children.clone();
    let before = order(&u);
    let (ra, rb) = (u.row_at(a), u.row_at(b));
    let click = |u: &mut crate::layers_drag_tests::Ui, p: Pos2| {
        u.button(p, true);
        u.button(p, false);
    };
    let rest = |u: &mut crate::layers_drag_tests::Ui| {
        for _ in 0..30 {
            u.frame(vec![]);
        }
    };
    // A click selects.
    click(&mut u, ra);
    assert_eq!(u.app.session.selection(), [a]);
    // A double click doesn't rename, and says why.
    click(&mut u, ra);
    assert!(u.app.ui.rename.is_none(), "no rename");
    assert!(u.app.ui.toast.as_ref().is_some_and(|(m, _)| m.contains("Shift+D")));
    rest(&mut u);
    // The eye and padlock spots don't hide or lock (the row is selected instead).
    let (eye, padlock) = (272.0, 250.0);
    for x in [eye, padlock] {
        u.frame(vec![Event::PointerMoved(Pos2::new(x, rb.y))]);
        click(&mut u, Pos2::new(x, rb.y));
        rest(&mut u);
    }
    let doc = u.app.session.doc().unwrap();
    assert!(doc.node(b).unwrap().visible && !doc.node(b).unwrap().locked, "not hidden or locked");
    assert_eq!(u.app.session.selection(), [b]);
    // Dragging a row doesn't reorder, and says why.
    u.app.ui.toast = None;
    u.drag_to(ra, rb + egui::vec2(0.0, 6.0));
    u.button(rb + egui::vec2(0.0, 6.0), false);
    rest(&mut u);
    assert_eq!(order(&u), before, "not reordered");
    assert!(u.app.ui.toast.as_ref().is_some_and(|(m, _)| m.contains("Shift+D")), "the drag says why");
    // Back in the design, the same double click renames.
    u.app.ui.right_tab = crate::RightTab::Design;
    u.frame(vec![]);
    click(&mut u, ra);
    click(&mut u, ra);
    assert!(u.app.ui.rename.is_some_and(|r| r.id == a));
    // A drag started in the design and dropped after switching to Dev Mode doesn't reorder either.
    u.app.ui.rename = None;
    rest(&mut u);
    u.app.ui.toast = None;
    let rf = u.row_at(f);
    u.drag_to(ra, rf);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.frame(vec![]);
    u.button(rf, false);
    rest(&mut u);
    assert_eq!(order(&u), before, "not reordered after the switch");
    assert!(u.app.ui.toast.as_ref().is_some_and(|(m, _)| m.contains("Shift+D")), "the drop says why");
    // So does a sweep down the eye column.
    u.app.ui.right_tab = crate::RightTab::Design;
    rest(&mut u);
    u.app.ui.toast = None;
    let (ea, eb) = (Pos2::new(eye, u.row_at(a).y), Pos2::new(eye, u.row_at(b).y));
    u.drag_to(ea, eb);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.frame(vec![]);
    u.button(eb, false);
    rest(&mut u);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.node(a).unwrap().visible && doc.node(b).unwrap().visible, "not hidden after the switch");
    assert!(u.app.ui.toast.as_ref().is_some_and(|(m, _)| m.contains("Shift+D")), "the sweep says why");
}

#[test]
fn dev_mode_pages_list_opens_pages_but_edits_none() {
    use egui::{Event, Pos2};
    let mut s = Session::new();
    let home = s.page().unwrap();
    s.execute("page.rename", &json!({"id": home, "name": "Home"})).unwrap();
    let specs = id(&s.execute("page.add", &json!({"name": "Specs"})).unwrap());
    s.execute("page.select", &json!({"id": home})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    let shapes = |u: &mut crate::layers_drag_tests::Ui| crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    let s = shapes(&mut u);
    let (rh, rs) = (crate::live_tests::text_center(&s, "Home"), crate::live_tests::text_center(&s, "Specs"));
    // The add button, found by its name in the AccessKit tree.
    u.ctx.enable_accesskit();
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let b = nodes.iter().find(|(_, n)| n.label() == Some("Add new page")).and_then(|(_, n)| n.bounds()).unwrap();
    let add = Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    u.ctx.disable_accesskit();
    // The pointer arrives first: a row that also takes drags counts a press there only then.
    let click = |u: &mut crate::layers_drag_tests::Ui, p: Pos2| {
        let button = |pressed| Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        u.frame(vec![Event::PointerMoved(p)]);
        u.frame(vec![button(true)]);
        u.frame(vec![button(false)]);
    };
    let rest = |u: &mut crate::layers_drag_tests::Ui| {
        for _ in 0..30 {
            u.frame(vec![]);
        }
    };
    let pages = |u: &crate::layers_drag_tests::Ui| u.app.session.doc().unwrap().pages.clone();
    let said_why = |u: &mut crate::layers_drag_tests::Ui| u.app.ui.toast.take().is_some_and(|(m, _)| m.contains("Shift+D"));
    // A click opens the page.
    click(&mut u, rs);
    assert_eq!(u.app.session.page().unwrap(), specs);
    // A double click doesn't rename, and says why.
    click(&mut u, rs);
    assert!(u.app.ui.rename_page.is_none(), "no rename");
    assert!(said_why(&mut u));
    rest(&mut u);
    // Dragging a page doesn't reorder, and says why.
    u.drag_to(rs, rh - egui::vec2(0.0, 10.0));
    u.button(rh - egui::vec2(0.0, 10.0), false);
    rest(&mut u);
    assert_eq!(pages(&u), [home, specs], "not reordered");
    assert!(said_why(&mut u), "the drag says why");
    // The add button adds no page, and says why.
    click(&mut u, add);
    assert_eq!(pages(&u), [home, specs], "no page added");
    assert!(said_why(&mut u));
    rest(&mut u);
    // The row's Duplicate page and Delete page do nothing, and say why.
    for item in ["Duplicate page", "Delete page"] {
        u.frame(vec![
            Event::PointerMoved(rs),
            Event::PointerButton { pos: rs, button: egui::PointerButton::Secondary, pressed: true, modifiers: Default::default() },
        ]);
        u.frame(vec![Event::PointerButton { pos: rs, button: egui::PointerButton::Secondary, pressed: false, modifiers: Default::default() }]);
        let s = shapes(&mut u);
        click(&mut u, crate::live_tests::text_center(&s, item));
        assert_eq!(pages(&u), [home, specs], "{item} changes no page");
        assert!(said_why(&mut u), "{item} says why");
        rest(&mut u);
    }
    // In the design the double click renames and the add button adds a page.
    u.app.ui.right_tab = crate::RightTab::Design;
    u.frame(vec![]);
    click(&mut u, rs);
    click(&mut u, rs);
    assert!(u.app.ui.rename_page.as_ref().is_some_and(|(p, _)| *p == specs));
    u.app.ui.rename_page = None;
    rest(&mut u);
    click(&mut u, add);
    assert_eq!(pages(&u).len(), 3, "a page is added");
}

#[test]
fn measurements_kept_on_the_canvas_show_until_hidden_and_follow_their_layers() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 30, "width": 120, "height": 40, "parent": f})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 120, "height": 40, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.run("devMode.addMeasurement", json!({"from": a, "to": b}));
    let labels = |u: &Ui| crate::dev_mode::saved_lines(&u.app).filter_map(|(_, g)| g.label.clone()).collect::<Vec<_>>();
    u.frame(vec![]);
    assert_eq!(labels(&u), ["20"], "the design shows them too");
    // View ▸ Measurements hides them; the file keeps them.
    u.run("view.measurements", json!({"on": false}));
    assert!(labels(&u).is_empty());
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().measurements.len(), 1);
    u.run("view.measurements", json!({}));
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.frame(vec![]);
    assert_eq!(labels(&u), ["20"]);
    u.run("node.set", json!({"id": b, "props": {"y": 110}}));
    u.frame(vec![]);
    assert_eq!(labels(&u), ["40"], "it follows the layer");
    // Hidden layers' measurements aren't drawn.
    u.run("node.set", json!({"id": b, "props": {"visible": false}}));
    u.frame(vec![]);
    assert!(labels(&u).is_empty());
}

/// Press at `from`, move to `to` in steps and let go there.
fn drag(u: &mut Ui, from: egui::Pos2, to: egui::Pos2) {
    u.button(from, true);
    for t in [0.25, 0.5, 1.0] {
        u.frame(vec![egui::Event::PointerMoved(from + (to - from) * t)]);
    }
    u.button(to, false);
}

#[test]
fn callouts_and_measurements_are_dragged_relabelled_and_removed_on_the_canvas() {
    use crate::dev_mode::Picked;
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 30, "width": 120, "height": 40, "parent": f})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 120, "height": 40, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    // From a's bottom to b's top: one upright line, 20 long; and a note on b.
    u.run("devMode.addMeasurement", json!({"from": a, "side": "bottom", "to": b, "toSide": "top"}));
    u.run("annotation.add", json!({"id": b, "label": "Primary"}));
    u.frames(2, Vec::new);
    let zoom = u.app.session.ds().unwrap().view.zoom;
    let line_mid = |u: &Ui| {
        let g = crate::dev_mode::saved_lines(&u.app).map(|(_, g)| g).find(|g| g.label.is_some()).cloned().unwrap();
        u.app.to_screen((g.x0 + g.x1) / 2.0, (g.y0 + g.y1) / 2.0)
    };
    let measurement = |u: &Ui| u.app.session.doc().unwrap().node(a).unwrap().measurements.first().cloned();
    // Dragged sideways: its line moves across itself, as far as the pointer went.
    let mid = line_mid(&u);
    drag(&mut u, mid, mid + egui::vec2(40.0, 0.0));
    let off = measurement(&u).unwrap().offset;
    assert!(off > 0.0 && (off - 40.0 / zoom).abs() <= 1.0, "{off} after 40 px at zoom {zoom}");
    assert!((line_mid(&u).x - (mid.x + 40.0)).abs() <= zoom as f32 + 0.5, "drawn where it was let go");
    assert!(matches!(u.app.ui.dev.picked, Some((Picked::Measurement(from, 0, _), _)) if from == a));
    // A double-click edits its label over it.
    let mid = line_mid(&u);
    for pressed in [true, false, true, false] {
        u.button(mid, pressed);
    }
    u.frames(2, Vec::new);
    u.frame(vec![egui::Event::Text("Gutter".into())]);
    u.key(mid, egui::Key::Enter);
    assert_eq!(measurement(&u).unwrap().label.as_deref(), Some("Gutter"));
    // Delete removes the picked measurement, not a layer.
    u.button(mid, true);
    u.button(mid, false);
    u.key(mid, egui::Key::Delete);
    assert!(measurement(&u).is_none());
    assert!(u.app.session.doc().unwrap().contains(a) && u.app.session.doc().unwrap().contains(b));
    // The callout beside b is dragged away: kept from b's top-right corner, and b is selected.
    let doc_b = u.app.session.doc().unwrap().world_bounds(b).unwrap();
    let corner = u.app.to_screen(doc_b.x1, doc_b.y0);
    let grab = corner + egui::vec2(24.0 + 40.0, 10.0);
    drag(&mut u, grab, grab + egui::vec2(60.0, 120.0));
    let at = u.app.session.doc().unwrap().node(b).unwrap().annotations[0].position.unwrap();
    assert!((at[0] - 84.0 / zoom).abs() <= 0.2 && (at[1] - 120.0 / zoom).abs() <= 0.2, "{at:?} at zoom {zoom}");
    assert_eq!(u.app.session.selection(), [b]);
    // Escape lets it go (b stays selected); picked again, Delete removes the note, not b.
    let callout = grab + egui::vec2(60.0, 120.0);
    u.key(callout, egui::Key::Escape);
    assert!(u.app.ui.dev.picked.is_none());
    assert_eq!(u.app.session.selection(), [b]);
    u.button(callout, true);
    u.button(callout, false);
    u.key(callout, egui::Key::Delete);
    assert!(u.app.session.doc().unwrap().node(b).unwrap().annotations.is_empty());
    assert!(u.app.session.doc().unwrap().contains(b));
    // Hidden with View ▸ Annotations, a callout takes no press.
    u.run("annotation.add", json!({"id": b, "label": "Hidden", "position": {"x": 84.0 / zoom, "y": 120.0 / zoom}}));
    u.run("view.annotations", json!({"on": false}));
    u.frames(2, Vec::new);
    u.button(callout, true);
    u.button(callout, false);
    assert!(u.app.ui.dev.picked.is_none());
}

/// The middle of the first labelled line of `a`'s measurements for which `which` holds, on screen.
fn kept_line(u: &Ui, which: impl Fn(&figcraft_engine::snap::Guide) -> bool) -> egui::Pos2 {
    let g = crate::dev_mode::saved_lines(&u.app).map(|(_, g)| g).find(|g| g.label.is_some() && which(g)).cloned().unwrap();
    u.app.to_screen((g.x0 + g.x1) / 2.0, (g.y0 + g.y1) / 2.0)
}

#[test]
fn a_measurement_moves_across_the_line_it_was_grabbed_by() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 40, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    // To the frame around it: level lines to its left and right, upright ones above and below.
    u.run("devMode.addMeasurement", json!({"from": a}));
    u.frames(2, Vec::new);
    let zoom = u.app.session.ds().unwrap().view.zoom;
    let offset = |u: &Ui| u.app.session.doc().unwrap().node(a).unwrap().measurements[0].offset;
    // An upright line dragged sideways moves; so does a level one dragged down.
    let upright = kept_line(&u, |g| g.x0 == g.x1);
    drag(&mut u, upright, upright + egui::vec2(40.0, 0.0));
    let first = offset(&u);
    assert!(first > 0.0 && (first - 40.0 / zoom).abs() <= 1.0, "{first} after 40 px sideways at zoom {zoom}");
    u.frames(2, Vec::new);
    let level = kept_line(&u, |g| g.y0 == g.y1);
    drag(&mut u, level, level + egui::vec2(0.0, 40.0));
    assert!(offset(&u) > first, "{} after 40 px down", offset(&u));
}

#[test]
fn what_is_picked_on_the_canvas_stays_itself_when_an_earlier_one_goes() {
    use figcraft_doc::Side;
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    for side in ["top", "left", "right"] {
        u.run("devMode.addMeasurement", json!({"from": a, "side": side}));
    }
    u.run("select.none", json!({}));
    u.frames(2, Vec::new);
    // The left side picked on the canvas, then the top one removed elsewhere (as from the Inspect
    // tab or an agent): Delete still removes the left one, now first in the list.
    let left = kept_line(&u, |g| g.x0 == g.x1 && g.x0 == 40.0);
    u.button(left, true);
    u.button(left, false);
    u.run("devMode.removeMeasurement", json!({"from": a, "index": 0}));
    u.frame(vec![]);
    u.key(left, egui::Key::Delete);
    let sides: Vec<_> = u.app.session.doc().unwrap().node(a).unwrap().measurements.iter().map(|m| m.side).collect();
    assert_eq!(sides, [Some(Side::Right)]);
    // Picked, then removed elsewhere: Delete has nothing to remove and leaves the other alone.
    let right = kept_line(&u, |g| g.x0 == g.x1);
    u.button(right, true);
    u.button(right, false);
    u.run("devMode.removeMeasurement", json!({"from": a, "index": 0}));
    u.run("devMode.addMeasurement", json!({"from": a, "side": "bottom"}));
    u.key(right, egui::Key::Delete);
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().measurements.len(), 1);
}

#[test]
fn two_notes_alike_stay_apart_and_delete_never_falls_through_to_the_layer() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 120, "height": 40, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    let places = [0.0, 120.0];
    let bounds = u.app.session.doc().unwrap().world_bounds(b).unwrap();
    let callout = |u: &Ui, k: usize| u.app.to_screen(bounds.x1 + 40.0, bounds.y0 + places[k]) + egui::vec2(10.0, 10.0);
    // One of the same note twice on b, in two places, picked (b selected with it), then one of
    // them removed elsewhere, before it or itself: Delete takes neither the other note nor b.
    for (picked, removed) in [(1, 1), (0, 0), (1, 0), (0, 1)] {
        for y in places {
            u.run("annotation.add", json!({"id": b, "label": "Same", "position": {"x": 40.0, "y": y}}));
        }
        u.frames(2, Vec::new);
        u.button(callout(&u, picked), true);
        u.button(callout(&u, picked), false);
        assert_eq!(u.app.session.selection(), [b]);
        u.run("annotation.remove", json!({"id": b, "index": removed}));
        u.frame(vec![]);
        u.key(callout(&u, picked), egui::Key::Delete);
        let doc = u.app.session.doc().unwrap();
        assert!(doc.contains(b), "the layer stays ({picked}, {removed})");
        assert_eq!(doc.node(b).unwrap().annotations.len(), 1, "the other note stays ({picked}, {removed})");
        u.run("annotation.remove", json!({"id": b, "index": 0}));
    }
    // That one Delete was the canvas's: the next one deletes the selected layer as usual.
    u.key(callout(&u, 0), egui::Key::Delete);
    assert!(!u.app.session.doc().unwrap().contains(b));
}

#[test]
fn a_picked_note_removed_and_added_again_at_once_is_not_taken_for_its_twin() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 120, "height": 40, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    let note = |y: f64| json!({"id": b, "label": "Same", "position": {"x": 40.0, "y": y}});
    for y in [0.0, 120.0] {
        u.run("annotation.add", note(y));
    }
    u.frames(2, Vec::new);
    let bounds = u.app.session.doc().unwrap().world_bounds(b).unwrap();
    let first = u.app.to_screen(bounds.x1 + 40.0, bounds.y0) + egui::vec2(10.0, 10.0);
    u.button(first, true);
    u.button(first, false);
    // Elsewhere, in one batch: the picked note goes and the same note comes back last, so the list
    // reads as before with the other one first.
    u.run(
        "command.batch",
        json!({"commands": [
            {"command": "annotation.remove", "params": {"id": b, "index": 0}},
            {"command": "annotation.add", "params": note(0.0)},
        ]}),
    );
    u.key(first, egui::Key::Delete);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.contains(b));
    assert_eq!(doc.node(b).unwrap().annotations.len(), 2, "neither note is removed");
}

#[test]
fn a_measurement_picked_off_the_page_or_hidden_is_not_deleted() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 30, "width": 120, "height": 40, "parent": f})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 120, "height": 40, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.run("devMode.addMeasurement", json!({"from": a, "to": b}));
    let count = |u: &Ui| u.app.session.doc().unwrap().node(a).unwrap().measurements.len();
    let page = u.app.session.ds().unwrap().page;
    // Picked with nothing selected, then another page shown: Delete there leaves it.
    u.run("select.none", json!({}));
    u.frames(2, Vec::new);
    let line = kept_line(&u, |_| true);
    u.button(line, true);
    u.button(line, false);
    u.run("page.add", json!({}));
    assert_ne!(u.app.session.ds().unwrap().page, page);
    u.frame(vec![]);
    u.key(line, egui::Key::Delete);
    assert_eq!(count(&u), 1, "a measurement on another page stays");
    // Picked, then a layer it measures to hidden: it no longer shows, and Delete leaves it.
    u.run("page.select", json!({"id": page}));
    u.frames(2, Vec::new);
    u.button(line, true);
    u.button(line, false);
    u.run("node.set", json!({"id": b, "props": {"visible": false}}));
    u.frame(vec![]);
    u.key(line, egui::Key::Delete);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(count(&u), 1, "a hidden measurement stays");
    assert!(doc.contains(a) && doc.contains(b));
    // Picked, then the frame around both layers hidden: it is hidden with them.
    u.run("node.set", json!({"id": b, "props": {"visible": true}}));
    u.frames(2, Vec::new);
    u.button(line, true);
    u.button(line, false);
    u.run("node.set", json!({"id": f, "props": {"visible": false}}));
    u.frame(vec![]);
    assert_eq!(crate::dev_mode::saved_lines(&u.app).count(), 0, "not drawn over the hidden frame");
    u.key(line, egui::Key::Delete);
    assert_eq!(count(&u), 1, "a measurement in a hidden frame stays");
}

#[test]
fn a_press_on_a_callout_before_it_is_drawn_again_picks_no_twin() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 120, "height": 40, "parent": f})).unwrap());
    let c = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 300, "width": 120, "height": 40, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    let note = |y: f64| json!({"id": b, "label": "Same", "position": {"x": 40.0, "y": y}});
    u.run("devMode.addMeasurement", json!({"from": c, "side": "bottom"}));
    let bounds = u.app.session.doc().unwrap().world_bounds(b).unwrap();
    let first = u.app.to_screen(bounds.x1 + 40.0, bounds.y0) + egui::vec2(10.0, 10.0);
    // An agent's batch lands (the first note goes, the same comes back last, in the same place),
    // then the press comes before the callouts are drawn again; Delete follows. First with layer c
    // selected, then with c's measurement picked too: neither c, its measurement nor a note goes.
    let batch = json!({"commands": [
        {"command": "annotation.remove", "params": {"id": b, "index": 0}},
        {"command": "annotation.add", "params": note(0.0)},
    ]});
    for overlay_picked in [false, true] {
        // The two notes, the top one first, drawn.
        while !u.app.session.doc().unwrap().node(b).unwrap().annotations.is_empty() {
            u.run("annotation.remove", json!({"id": b, "index": 0}));
        }
        for y in [0.0, 120.0] {
            u.run("annotation.add", note(y));
        }
        u.run("select.set", json!({"ids": [c]}));
        u.frames(2, Vec::new);
        let line = kept_line(&u, |_| true);
        if overlay_picked {
            u.button(line, true);
            u.button(line, false);
            assert!(u.app.ui.dev.picked.is_some());
        }
        u.app.session.execute("command.batch", &batch).unwrap();
        u.button(first, true);
        u.button(first, false);
        assert_eq!(u.app.session.selection(), [c], "the press selects nothing ({overlay_picked})");
        u.key(first, egui::Key::Delete);
        let doc = u.app.session.doc().unwrap();
        assert!(doc.contains(b) && doc.contains(c), "no layer is deleted ({overlay_picked})");
        assert_eq!(doc.node(c).unwrap().measurements.len(), 1, "the measurement stays ({overlay_picked})");
        let positions: Vec<_> = doc.node(b).unwrap().annotations.iter().map(|a| a.position).collect();
        assert_eq!(positions.len(), 2, "neither note is removed ({overlay_picked})");
        assert!(positions.contains(&Some([40.0, 120.0])), "the note below stays ({overlay_picked})");
    }
}

#[test]
fn a_press_on_a_callout_of_the_page_just_left_goes_nowhere() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 120, "height": 40, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.run("annotation.add", json!({"id": b, "label": "Note", "position": {"x": 40.0, "y": 0.0}}));
    let first = u.app.session.ds().unwrap().page;
    u.run("page.add", json!({}));
    let second = u.app.session.ds().unwrap().page;
    u.run("page.select", json!({"id": first}));
    u.run("select.none", json!({}));
    u.frames(2, Vec::new);
    let bounds = u.app.session.doc().unwrap().world_bounds(b).unwrap();
    let callout = u.app.to_screen(bounds.x1 + 40.0, bounds.y0) + egui::vec2(10.0, 10.0);
    // The other page shows (the file itself unchanged), and the press on the old callout comes
    // before the canvas is drawn again: it neither goes back to that page nor picks the note.
    u.app.session.execute("page.select", &json!({"id": second})).unwrap();
    u.button(callout, true);
    u.button(callout, false);
    assert_eq!(u.app.session.ds().unwrap().page, second);
    assert!(u.app.session.selection().is_empty());
    u.key(callout, egui::Key::Delete);
    assert_eq!(u.app.session.doc().unwrap().node(b).unwrap().annotations.len(), 1);
}

#[test]
fn a_press_on_a_label_just_hidden_never_reaches_the_layer_under_it() {
    press_on_a_label_just_hidden(false);
}

#[test]
fn a_press_with_the_measurement_tool_on_a_label_just_hidden_measures_nothing() {
    press_on_a_label_just_hidden(true);
}

/// A press on a kept measurement's label, then on its line, each still on screen just after View ▸
/// Measurements went off (`measure`: with the Measurement tool): neither selects, deletes nor
/// measures anything.
fn press_on_a_label_just_hidden(measure: bool) {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    // A layer filling the frame, under the measured ones and the label.
    let under = id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 300, "height": 400, "parent": f})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 30, "width": 120, "height": 40, "parent": f})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 150, "width": 120, "height": 40, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.run("devMode.addMeasurement", json!({"from": a, "to": b}));
    u.run("select.none", json!({}));
    if measure {
        u.run("tool.measure", json!({}));
    }
    u.frames(2, Vec::new);
    let measured = |u: &Ui| [under, a, b].map(|n| u.app.session.doc().unwrap().node(n).unwrap().measurements.len());
    let label = crate::dev_mode::first_label(&u.app).expect("a label drawn");
    // View ▸ Measurements goes off, and the press on the label still on screen comes before the
    // canvas is drawn again: it selects nothing, and Delete deletes nothing.
    u.app.session.execute("view.measurements", &json!({"on": false})).unwrap();
    u.button(label, true);
    u.button(label, false);
    assert!(u.app.session.selection().is_empty());
    assert_eq!(measured(&u), [0, 1, 0], "nothing is measured");
    u.key(label, egui::Key::Delete);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.contains(under), "the layer under the label stays");
    assert_eq!(doc.node(a).unwrap().measurements.len(), 1);
    // Shown again, then the same on its line, away from the label.
    u.run("view.measurements", json!({"on": true}));
    u.frames(2, Vec::new);
    let g = crate::dev_mode::saved_lines(&u.app).map(|(_, g)| g).find(|g| g.label.is_some()).cloned().unwrap();
    let on_line = u.app.to_screen(g.x0 + (g.x1 - g.x0) / 8.0, g.y0 + (g.y1 - g.y0) / 8.0);
    let label = crate::dev_mode::first_label(&u.app).unwrap();
    assert!((on_line - label).length() > 20.0, "the press is away from the label");
    u.app.session.execute("view.measurements", &json!({"on": false})).unwrap();
    u.button(on_line, true);
    u.button(on_line, false);
    assert!(u.app.session.selection().is_empty());
    assert_eq!(measured(&u), [0, 1, 0], "nothing is measured");
    u.key(on_line, egui::Key::Delete);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.contains(under), "the layer under the line stays");
    assert_eq!(doc.node(a).unwrap().measurements.len(), 1);
}

#[test]
fn a_long_measurement_label_fits_across_the_canvas() {
    let mut s = Session::new();
    let a = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 30, "width": 120, "height": 40})).unwrap());
    let mut u = Ui::new(s);
    let long = "W".repeat(200);
    u.run("devMode.addMeasurement", json!({"from": a, "side": "top", "label": long}));
    u.run("select.none", json!({}));
    u.frames(2, Vec::new);
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    let (_, _, size) = crate::live_tests::texts(&shapes).into_iter().find(|(t, ..)| *t == long).expect("the label is drawn");
    assert!(size.x < u.app.canvas.rect.width(), "{} across a canvas of {}", size.x, u.app.canvas.rect.width());
    // Its label field holds all of it.
    let at = crate::dev_mode::first_label(&u.app).expect("a label drawn");
    for pressed in [true, false, true, false] {
        u.button(at, pressed);
    }
    assert_eq!(crate::dev_mode::label_text(&u.app), Some(long.as_str()));
}

/// A frame with a layer filling it (`under`) and a measurement between two layers over it, drawn,
/// nothing selected; with the measurement's `from` and a point on its line away from its label.
fn line_over_a_layer() -> (Ui, figcraft_doc::NodeId, figcraft_doc::NodeId, egui::Pos2) {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let under = id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 300, "height": 400, "parent": f})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 30, "width": 120, "height": 40, "parent": f})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 150, "width": 120, "height": 40, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.run("devMode.addMeasurement", json!({"from": a, "to": b}));
    u.run("select.none", json!({}));
    u.frames(2, Vec::new);
    let g = crate::dev_mode::saved_lines(&u.app).map(|(_, g)| g).find(|g| g.label.is_some()).cloned().unwrap();
    let on_line = u.app.to_screen(g.x0 + (g.x1 - g.x0) / 8.0, g.y0 + (g.y1 - g.y0) / 8.0);
    assert!((on_line - crate::dev_mode::first_label(&u.app).unwrap()).length() > 20.0, "away from the label");
    (u, under, a, on_line)
}

/// The AccessKit node of the canvas overlay named starting with `name`: (its id, whether selected,
/// whether focused).
fn overlay_node(u: &mut Ui, name: &str) -> Option<(egui::accesskit::NodeId, bool, bool)> {
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    let focus = tree.focus;
    tree.nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::ListBoxOption && n.label().is_some_and(|l| l.starts_with(name)))
        .map(|(id, n)| (*id, n.is_selected() == Some(true), *id == focus))
}

/// Give the keyboard to AccessKit node `node`, as assistive technology does.
fn focus_node(u: &mut Ui, node: egui::accesskit::NodeId) {
    use egui::accesskit::{Action, ActionRequest, TreeId};
    u.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::Focus,
        target_tree: TreeId::ROOT,
        target_node: node,
        data: None,
    })]);
    u.frame(vec![]);
}

/// The role and name of the AccessKit node that has the keyboard.
fn focused_node(u: &mut Ui) -> (egui::accesskit::Role, String) {
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    let n = tree.nodes.iter().find(|(id, _)| *id == tree.focus).map(|(_, n)| n).expect("the focused node");
    (n.role(), n.label().unwrap_or_default().to_string())
}

#[test]
fn a_focused_callout_whose_twin_took_its_place_takes_no_key() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 120, "height": 40, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    // Two notes alike but for where their callouts are.
    u.run("annotation.add", json!({"id": b, "label": "Twin", "position": {"x": 40.0, "y": 0.0}}));
    u.run("annotation.add", json!({"id": b, "label": "Twin", "position": {"x": 40.0, "y": 120.0}}));
    u.run("select.none", json!({}));
    u.ctx.enable_accesskit();
    u.frames(2, Vec::new);
    let (node, ..) = overlay_node(&mut u, "Twin").expect("a callout's node");
    focus_node(&mut u, node);
    assert_eq!(focused_node(&mut u).0, egui::accesskit::Role::ListBoxOption, "a callout has the keyboard");
    // Elsewhere (a collaborator, an agent), the two swap places: which one is focused can't be told.
    let doc = u.app.session.doc().unwrap();
    let at = |k: usize| doc.node(b).unwrap().annotations[k].position.unwrap();
    let (first, second) = (at(0), at(1));
    let pos = |p: [f64; 2]| json!({"x": p[0], "y": p[1]});
    let batch = json!({"commands": [
        {"command": "annotation.edit", "params": {"id": b, "index": 0, "position": pos(second)}},
        {"command": "annotation.edit", "params": {"id": b, "index": 1, "position": pos(first)}},
    ]});
    u.app.session.execute("command.batch", &batch).unwrap();
    key_press(&mut u, egui::Key::Delete, egui::Modifiers::NONE);
    u.frames(2, Vec::new);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.contains(b), "the layer stays");
    assert_eq!(doc.node(b).unwrap().annotations.len(), 2, "neither note is removed");
    assert_eq!(u.ctx.memory(|m| m.focused()), crate::a11y::canvas_id(&u.ctx), "the canvas has the keyboard back");
}

#[test]
fn a_menu_opened_from_the_keyboard_takes_it_and_gives_it_back() {
    let (mut u, under, a, _) = line_over_a_layer();
    // A callout shows too: another overlay the keyboard could reach behind the menu.
    u.run("annotation.add", json!({"id": a, "label": "Spacing", "position": {"x": 40.0, "y": 0.0}}));
    u.run("select.none", json!({}));
    u.ctx.enable_accesskit();
    u.frames(2, Vec::new);
    let (node, ..) = overlay_node(&mut u, "80").expect("the measurement's node");
    focus_node(&mut u, node);
    // Shift+F10 opens its menu, with the keyboard on the first item: Delete there removes nothing.
    key_press(&mut u, egui::Key::F10, egui::Modifiers::SHIFT);
    u.frames(2, Vec::new);
    assert_eq!(focused_node(&mut u), (egui::accesskit::Role::MenuItem, "Edit label".to_string()));
    key_press(&mut u, egui::Key::Delete, egui::Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().measurements.len(), 1, "Delete in the menu removes nothing");
    // Escape closes it and gives the keyboard back to the measurement.
    key_press(&mut u, egui::Key::Escape, egui::Modifiers::NONE);
    u.frames(2, Vec::new);
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    assert!(!crate::live_tests::has_text(&shapes, "Remove measurement"), "the menu is closed");
    let (_, selected, focused) = overlay_node(&mut u, "80").unwrap();
    assert!(selected && focused, "back on the measurement, still picked");
    // Opened again, Shift+Tab out of it (to the overlays behind it) closes it: no key lands behind
    // a menu still showing.
    key_press(&mut u, egui::Key::F10, egui::Modifiers::SHIFT);
    u.frames(2, Vec::new);
    assert_eq!(focused_node(&mut u).0, egui::accesskit::Role::MenuItem);
    key_press(&mut u, egui::Key::Tab, egui::Modifiers::SHIFT);
    u.frames(2, Vec::new);
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    assert!(!crate::live_tests::has_text(&shapes, "Remove measurement"), "the menu closed as the keyboard left it");
    assert_ne!(focused_node(&mut u).0, egui::accesskit::Role::MenuItem);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.node(a).unwrap().measurements.len() == 1 && doc.node(a).unwrap().annotations.len() == 1);
    focus_node(&mut u, node);
    // Opened again, Enter on its first item edits the label.
    key_press(&mut u, egui::Key::F10, egui::Modifiers::SHIFT);
    u.frames(2, Vec::new);
    key_press(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
    u.frames(2, Vec::new);
    assert!(crate::dev_mode::label_line(&u.app).is_some(), "the label field is open");
    let doc = u.app.session.doc().unwrap();
    assert!(doc.contains(under) && doc.node(a).unwrap().measurements.len() == 1);
}

/// Give the canvas the keyboard, as a press on it does.
fn focus_canvas(u: &mut Ui) {
    let canvas = crate::a11y::canvas_id(&u.ctx).expect("the canvas");
    u.ctx.memory_mut(|m| m.request_focus(canvas));
    u.frames(2, Vec::new);
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(canvas));
}

#[test]
fn tab_from_the_canvas_reaches_a_measurement_with_the_measurement_tool() {
    let (mut u, under, a, _) = line_over_a_layer();
    u.ctx.enable_accesskit();
    // With the Move tool, Tab is the canvas's: the next layer, not the measurement.
    focus_canvas(&mut u);
    key_press(&mut u, egui::Key::Tab, egui::Modifiers::NONE);
    u.frames(2, Vec::new);
    assert_ne!(focused_node(&mut u).0, egui::accesskit::Role::ListBoxOption, "Tab steps the layers");
    // With the Measurement tool, Tab from the canvas goes to the measurement and picks it.
    u.run("select.none", json!({}));
    u.run("tool.measure", json!({}));
    focus_canvas(&mut u);
    key_press(&mut u, egui::Key::Tab, egui::Modifiers::NONE);
    u.frames(2, Vec::new);
    let (_, selected, focused) = overlay_node(&mut u, "80").expect("the measurement's node");
    assert!(selected && focused, "reached and picked from the canvas");
    // And Delete there removes it, giving the keyboard back to the canvas.
    key_press(&mut u, egui::Key::Delete, egui::Modifiers::NONE);
    u.frames(2, Vec::new);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.node(a).unwrap().measurements.is_empty() && doc.contains(under));
    assert_eq!(u.ctx.memory(|m| m.focused()), crate::a11y::canvas_id(&u.ctx));
}

#[test]
fn tab_and_shift_tab_step_through_the_measurements() {
    let mut s = Session::new();
    let ids: Vec<_> =
        (0..3).map(|i| id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 40 + i * 120, "width": 120, "height": 60})).unwrap())).collect();
    let mut u = Ui::new(s);
    for (n, label) in ids.iter().zip(["One", "Two", "Three"]) {
        u.run("devMode.addMeasurement", json!({"from": n, "side": "top", "label": label}));
    }
    u.run("select.none", json!({}));
    u.run("tool.measure", json!({}));
    u.ctx.enable_accesskit();
    u.frames(2, Vec::new);
    focus_canvas(&mut u);
    let on = |u: &mut Ui| focused_node(u).1;
    let mut seen = Vec::new();
    for _ in 0..3 {
        key_press(&mut u, egui::Key::Tab, egui::Modifiers::NONE);
        u.frames(2, Vec::new);
        seen.push(on(&mut u));
    }
    assert!(seen.iter().all(|s| s.contains("measurement")), "{seen:?}");
    assert!(seen[0] != seen[1] && seen[1] != seen[2] && seen[0] != seen[2], "each Tab goes on to the next: {seen:?}");
    key_press(&mut u, egui::Key::Tab, egui::Modifiers::SHIFT);
    u.frames(2, Vec::new);
    assert_eq!(on(&mut u), seen[1], "Shift+Tab goes back");
    key_press(&mut u, egui::Key::Tab, egui::Modifiers::SHIFT);
    u.frames(2, Vec::new);
    assert_eq!(on(&mut u), seen[0]);
    assert!(u.app.session.selection().is_empty(), "no layer is selected on the way");
}

#[test]
fn escape_right_after_tab_from_the_canvas_lets_the_measurement_go() {
    let (mut u, _, a, _) = line_over_a_layer();
    u.ctx.enable_accesskit();
    // The canvas has the keyboard from a press on it (away from the layers).
    let empty = u.app.canvas.rect.right_bottom() - egui::vec2(6.0, 6.0);
    u.button(empty, true);
    u.button(empty, false);
    u.run("select.none", json!({}));
    u.run("tool.measure", json!({}));
    u.frames(2, Vec::new);
    let canvas = crate::a11y::canvas_id(&u.ctx);
    assert_eq!(u.ctx.memory(|m| m.focused()), canvas);
    // Tab, and Escape on the very next pass: the measurement takes the Escape and lets go, and the
    // canvas has the keyboard again.
    let key = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    u.frame(vec![key(egui::Key::Tab, true)]);
    u.frame(vec![key(egui::Key::Tab, false), key(egui::Key::Escape, true)]);
    u.frame(vec![key(egui::Key::Escape, false)]);
    u.frames(2, Vec::new);
    assert_eq!(u.ctx.memory(|m| m.focused()), canvas, "the canvas has the keyboard");
    let (_, selected, _) = overlay_node(&mut u, "80").expect("the measurement's node");
    assert!(!selected, "the measurement is let go");
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().measurements.len(), 1);
}

#[test]
fn a_focused_overlay_that_goes_or_is_let_go_gives_the_canvas_the_keyboard() {
    let (mut u, _, a, _) = line_over_a_layer();
    u.ctx.enable_accesskit();
    u.frames(2, Vec::new);
    let canvas = crate::a11y::canvas_id(&u.ctx);
    // Escape on it: let go, and the canvas has the keyboard.
    let (node, ..) = overlay_node(&mut u, "80").expect("the measurement's node");
    focus_node(&mut u, node);
    key_press(&mut u, egui::Key::Escape, egui::Modifiers::NONE);
    u.frames(2, Vec::new);
    assert_eq!(u.ctx.memory(|m| m.focused()), canvas, "Escape gives the canvas the keyboard");
    let (_, selected, _) = overlay_node(&mut u, "80").unwrap();
    assert!(!selected, "and lets the measurement go");
    // Hidden while it has the keyboard: the canvas has it back.
    let (node, ..) = overlay_node(&mut u, "80").unwrap();
    focus_node(&mut u, node);
    assert!(overlay_node(&mut u, "80").unwrap().2);
    u.run("view.measurements", json!({"on": false}));
    u.frames(3, Vec::new);
    assert!(overlay_node(&mut u, "80").is_none(), "hidden");
    assert_eq!(u.ctx.memory(|m| m.focused()), canvas, "the canvas has the keyboard back");
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().measurements.len(), 1);
}

#[test]
fn a_menu_left_open_goes_when_another_overlay_takes_the_keyboard() {
    let (mut u, _, a, on_line) = line_over_a_layer();
    u.run("annotation.add", json!({"id": a, "label": "Spacing", "position": {"x": 40.0, "y": 0.0}}));
    u.run("select.none", json!({}));
    u.ctx.enable_accesskit();
    u.frames(2, Vec::new);
    // The measurement's menu, opened with the pointer.
    let right = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() };
    u.frame(vec![egui::Event::PointerMoved(on_line), right(on_line, true)]);
    u.frame(vec![right(on_line, false)]);
    u.frames(2, Vec::new);
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    assert!(crate::live_tests::has_text(&shapes, "Remove measurement"), "its menu is open");
    // Assistive technology moves the keyboard to the callout: the menu goes, and the keys are the
    // callout's.
    let (node, ..) = overlay_node(&mut u, "Spacing").expect("the callout's node");
    focus_node(&mut u, node);
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    assert!(!crate::live_tests::has_text(&shapes, "Remove measurement"), "the menu is closed");
    key_press(&mut u, egui::Key::Delete, egui::Modifiers::NONE);
    u.frames(2, Vec::new);
    let n = u.app.session.doc().unwrap().node(a).unwrap().clone();
    assert!(n.annotations.is_empty(), "Delete removes the callout");
    assert_eq!(n.measurements.len(), 1, "and leaves the measurement");
}

#[test]
fn the_keyboard_reaches_a_kept_measurement_and_a_callout_and_removes_them() {
    let (mut u, under, a, _) = line_over_a_layer();
    u.run("annotation.add", json!({"id": a, "label": "Spacing", "position": {"x": 40.0, "y": 0.0}}));
    u.run("select.none", json!({}));
    u.ctx.enable_accesskit();
    u.frames(2, Vec::new);
    // Each shows as a named option, the measurement by its label.
    let (m, selected, _) = overlay_node(&mut u, "80").expect("the measurement's node");
    assert!(!selected);
    assert!(overlay_node(&mut u, "Spacing").is_some(), "the callout's node");
    // Focused (as assistive technology or Tab moves there), it is picked and says so.
    use egui::accesskit::{Action, ActionRequest, TreeId};
    u.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::Focus,
        target_tree: TreeId::ROOT,
        target_node: m,
        data: None,
    })]);
    u.frame(vec![]);
    let (_, selected, focused) = overlay_node(&mut u, "80").unwrap();
    assert!(selected && focused, "picked and focused");
    // Shift+Tab moves back to the callout (the callouts come first), which picks it and selects
    // its layer.
    let key = |u: &mut Ui, key, modifiers| {
        for pressed in [true, false] {
            u.frame(vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
        }
    };
    key(&mut u, egui::Key::Tab, egui::Modifiers::SHIFT);
    u.frame(vec![]);
    let (_, selected, focused) = overlay_node(&mut u, "Spacing").unwrap();
    assert!(selected && focused, "Shift+Tab reaches the callout");
    assert_eq!(u.app.session.selection(), [a]);
    // Delete removes the note, not its layer, and the canvas has the keyboard again.
    key(&mut u, egui::Key::Delete, egui::Modifiers::NONE);
    u.frame(vec![]);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.contains(a) && doc.contains(under));
    assert!(doc.node(a).unwrap().annotations.is_empty(), "the note is removed");
    assert_eq!(doc.node(a).unwrap().measurements.len(), 1, "the measurement stays");
    assert_eq!(u.ctx.memory(|m| m.focused()), crate::a11y::canvas_id(&u.ctx), "back on the canvas");
    // Back to the measurement: Delete removes it.
    let (m, ..) = overlay_node(&mut u, "80").unwrap();
    u.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::Focus,
        target_tree: TreeId::ROOT,
        target_node: m,
        data: None,
    })]);
    u.frame(vec![]);
    key(&mut u, egui::Key::Delete, egui::Modifiers::NONE);
    u.frame(vec![]);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.node(a).unwrap().measurements.is_empty() && doc.contains(under) && doc.contains(a));
}

fn key_press(u: &mut Ui, key: egui::Key, modifiers: egui::Modifiers) {
    for pressed in [true, false] {
        u.frame(vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
    }
}

#[test]
fn delete_while_editing_a_vector_removes_its_points_not_its_note() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 120, "height": 40, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.run("annotation.add", json!({"id": b, "label": "Note", "position": {"x": 40.0, "y": 0.0}}));
    u.run("select.none", json!({}));
    u.frames(2, Vec::new);
    let bounds = u.app.session.doc().unwrap().world_bounds(b).unwrap();
    let callout = u.app.to_screen(bounds.x1 + 40.0, bounds.y0) + egui::vec2(10.0, 10.0);
    // The callout picked (its layer selected with it), then Enter edits the layer's points.
    u.button(callout, true);
    u.button(callout, false);
    assert_eq!(u.app.session.selection(), [b]);
    key_press(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
    assert!(u.app.session.ds().unwrap().vector_edit.is_some(), "editing its points");
    let points = |u: &Ui| figcraft_engine::vectoredit::network(u.app.session.doc().unwrap(), b).map_or(0, |n| n.vertices.len());
    let before = points(&u);
    // Every point picked from the keyboard, Delete is the editor's: it removes points, not the note.
    key_press(&mut u, egui::Key::A, egui::Modifiers::COMMAND);
    key_press(&mut u, egui::Key::Delete, egui::Modifiers::NONE);
    u.frames(2, Vec::new);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.node(b).map(|n| n.annotations.len()), Some(1), "the note stays");
    assert!(points(&u) < before, "points are removed: {} of {before}", points(&u));
}

#[test]
fn a_click_settled_in_one_frame_leaves_the_measurement_where_it_was() {
    let (mut u, _, a, on_line) = line_over_a_layer();
    let offset = |u: &Ui| u.app.session.doc().unwrap().node(a).unwrap().measurements[0].offset;
    let before = offset(&u);
    // The overlay sees the press and the release in one input pass: it picks the line and holds
    // no press after it.
    u.frame(vec![egui::Event::PointerMoved(on_line)]);
    assert!(crate::dev_mode::click_in_one_pass(&mut u.app, &u.ctx, on_line), "the line takes the click");
    let picked = u.app.ui.dev.picked.as_ref().map(|p| p.0);
    assert!(matches!(picked, Some(crate::dev_mode::Picked::Measurement(from, _, _)) if from == a), "the line is picked");
    assert!(!crate::dev_mode::pressing(&u.app), "settled already");
    // The pointer then moves well away: nothing follows it.
    u.frame(vec![egui::Event::PointerMoved(on_line + egui::vec2(40.0, 0.0))]);
    u.frames(2, Vec::new);
    assert_eq!(offset(&u), before, "not moved");
    assert!(!crate::dev_mode::pressing(&u.app));
}

#[test]
fn a_drag_let_go_on_the_canvas_lands_there_whatever_the_pointer_did_next() {
    let (mut u, _, a, on_line) = line_over_a_layer();
    let zoom = u.app.session.ds().unwrap().view.zoom;
    u.button(on_line, true);
    u.frame(vec![egui::Event::PointerMoved(on_line + egui::vec2(10.0, 0.0))]);
    u.frame(vec![egui::Event::PointerMoved(on_line + egui::vec2(20.0, 0.0))]);
    // Let go 30 to the right, then on out over the panel on the left in the same frame.
    let drop = on_line + egui::vec2(30.0, 0.0);
    let outside = egui::pos2(u.app.canvas.rect.min.x - 20.0, drop.y);
    u.frame(vec![
        egui::Event::PointerMoved(drop),
        egui::Event::PointerButton { pos: drop, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() },
        egui::Event::PointerMoved(outside),
    ]);
    u.frames(2, Vec::new);
    let m = &u.app.session.doc().unwrap().node(a).unwrap().measurements[0];
    assert!((m.offset.abs() - 30.0 / zoom).abs() <= 1.0, "dropped where let go: {} at zoom {zoom}", m.offset);
}

#[test]
fn escape_during_a_drag_leaves_the_callout_or_measurement_where_it_was() {
    let (mut u, _, a, on_line) = line_over_a_layer();
    u.run("annotation.add", json!({"id": a, "label": "Primary"}));
    u.frames(2, Vec::new);
    let kept = |u: &Ui| {
        let n = u.app.session.doc().unwrap().node(a).unwrap();
        (n.measurements[0].offset, n.annotations[0].position)
    };
    let b = u.app.session.doc().unwrap().world_bounds(a).unwrap();
    let grab = u.app.to_screen(b.x1, b.y0) + egui::vec2(24.0 + 40.0, 10.0);
    assert_eq!(crate::dev_mode::callouts_at(&u.app, grab), 1, "the callout is there");
    for from in [on_line, grab] {
        let before = kept(&u);
        let to = from + egui::vec2(40.0, 30.0);
        u.button(from, true);
        u.frame(vec![egui::Event::PointerMoved(to)]);
        assert!(crate::dev_mode::pressing(&u.app), "dragged");
        u.key(to, egui::Key::Escape);
        assert!(!crate::dev_mode::pressing(&u.app), "Escape calls the drag off");
        u.button(to + egui::vec2(10.0, 0.0), false);
        u.frames(2, Vec::new);
        assert_eq!(kept(&u), before, "let go after Escape, it stays where it was");
    }
}

#[test]
fn a_right_click_that_starts_off_a_line_opens_the_canvas_menu() {
    let (mut u, _, _, on_line) = line_over_a_layer();
    // The line runs down the screen: pressed 6 points beside it (out of its reach), let go 4
    // beside it (in its reach, still a click).
    let right = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() };
    let (down_at, up_at) = (on_line + egui::vec2(6.0, 0.0), on_line + egui::vec2(4.0, 0.0));
    u.frame(vec![egui::Event::PointerMoved(down_at), right(down_at, true)]);
    u.frame(vec![egui::Event::PointerMoved(up_at), right(up_at, false)]);
    u.frame(vec![]);
    assert!(u.app.ui.context_menu.is_some(), "the canvas menu opens");
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    assert!(!crate::live_tests::has_text(&shapes, "Remove measurement"), "not the measurement's");
}

#[test]
fn a_right_press_let_go_off_the_canvas_claims_no_later_right_click() {
    let (mut u, _, _, on_line) = line_over_a_layer();
    let right = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() };
    // A right press on the line, let go out over the panel on the left.
    u.frame(vec![egui::Event::PointerMoved(on_line), right(on_line, true)]);
    let outside = egui::pos2(u.app.canvas.rect.min.x - 20.0, on_line.y);
    u.frame(vec![egui::Event::PointerMoved(outside), right(outside, false)]);
    // Its menu closed from the keyboard.
    key_press(&mut u, egui::Key::Escape, egui::Modifiers::NONE);
    u.frame(vec![]);
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    assert!(!crate::live_tests::has_text(&shapes, "Remove measurement"), "the measurement's menu is closed");
    assert!(u.app.ui.context_menu.is_none());
    // Back on the canvas, away from the line, a fresh right press comes in the same frame.
    let away = on_line + egui::vec2(60.0, 0.0);
    u.frame(vec![egui::Event::PointerMoved(away), right(away, true)]);
    u.frame(vec![right(away, false)]);
    u.frame(vec![]);
    assert!(u.app.ui.context_menu.is_some(), "the canvas menu opens");
}

#[test]
fn delete_leaves_a_measurement_whose_menu_is_open() {
    let (mut u, under, a, on_line) = line_over_a_layer();
    let right = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() };
    u.frame(vec![egui::Event::PointerMoved(on_line), right(on_line, true)]);
    u.frame(vec![right(on_line, false)]);
    u.frame(vec![]);
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    assert!(crate::live_tests::has_text(&shapes, "Remove measurement"), "its menu is open");
    // The canvas has the keyboard: Delete there removes nothing behind the menu.
    key_press(&mut u, egui::Key::Delete, egui::Modifiers::NONE);
    u.frames(2, Vec::new);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.contains(under), "the layer under it stays");
    assert_eq!(doc.node(a).unwrap().measurements.len(), 1, "the measurement stays");
    // Escape closes the menu; Delete then removes the measurement still picked.
    key_press(&mut u, egui::Key::Escape, egui::Modifiers::NONE);
    u.frames(2, Vec::new);
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    assert!(!crate::live_tests::has_text(&shapes, "Remove measurement"), "the menu is closed");
    key_press(&mut u, egui::Key::Delete, egui::Modifiers::NONE);
    u.frames(2, Vec::new);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.contains(under) && doc.node(a).unwrap().measurements.is_empty());
}

#[test]
fn hovering_a_kept_measurement_clears_the_tools_hover() {
    let (mut u, under, _, on_line) = line_over_a_layer();
    // Over the layer under the line, away from it: the layer is hovered.
    let away = on_line + egui::vec2(60.0, 0.0);
    u.frame(vec![egui::Event::PointerMoved(away)]);
    u.frame(vec![]);
    assert_eq!(u.app.session.ds().unwrap().hover, Some(under));
    // Onto the line: nothing is hovered there but it, and the line still shows.
    u.frame(vec![egui::Event::PointerMoved(on_line)]);
    u.frame(vec![]);
    assert_eq!(u.app.session.ds().unwrap().hover, None);
    assert!(u.app.session.tool.overlay.guides.is_empty() && u.app.session.tool.overlay.measure_box.is_none());
    assert!(crate::dev_mode::saved_lines(&u.app).count() > 0, "the kept measurement still shows");
}

#[test]
fn the_focus_view_hides_a_measurement_to_a_layer_outside_its_frame() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let g = id(&s.execute("frame.create", &json!({"x": 400, "y": 0, "width": 300, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 30, "width": 120, "height": 40, "parent": f})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 420, "y": 150, "width": 120, "height": 40, "parent": g})).unwrap());
    let mut u = Ui::new(s);
    u.run("devMode.addMeasurement", json!({"from": a, "to": b}));
    u.run("devMode.addMeasurement", json!({"from": a, "side": "top"}));
    u.frames(2, Vec::new);
    assert_eq!(saved_count(&u), 2);
    // Focused on a's frame: its side measurement stays, the one out to b's frame goes.
    u.run("dev.focus", json!({"id": f}));
    u.frames(2, Vec::new);
    assert_eq!(saved_count(&u), 1);
}

/// How many kept measurements show their lines.
fn saved_count(u: &Ui) -> usize {
    let mut seen: Vec<crate::dev_mode::Picked> = Vec::new();
    for (l, _) in crate::dev_mode::saved_lines(&u.app) {
        if !seen.contains(&l.what) {
            seen.push(l.what);
        }
    }
    seen.len()
}

#[test]
fn a_drag_along_a_measurement_keeps_its_offset() {
    let (mut u, _, a, on_line) = line_over_a_layer();
    u.run("devMode.editMeasurement", json!({"from": a, "index": 0, "offset": 0.5}));
    u.frames(2, Vec::new);
    // The line runs down the screen: dragged along itself, it doesn't move across.
    drag(&mut u, on_line, on_line + egui::vec2(0.0, 12.0));
    u.frames(2, Vec::new);
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().measurements[0].offset, 0.5);
}

#[test]
fn a_press_on_a_line_after_a_pan_before_it_is_drawn_again_picks_the_line() {
    let (mut u, under, a, on_line) = line_over_a_layer();
    // The view pans, and the press on the line where it was drawn comes before it is drawn again:
    // the measurement seen there is picked, not the layer under it.
    let before = u.app.to_screen(0.0, 0.0);
    u.app.session.execute("view.pan", &json!({"dx": 1, "dy": 0, "big": true})).unwrap();
    assert!((u.app.to_screen(0.0, 0.0) - before).length() > 6.0, "the view moved past the line's reach");
    u.button(on_line, true);
    u.button(on_line, false);
    assert!(u.app.session.selection().is_empty(), "no layer is selected");
    u.key(on_line, egui::Key::Delete);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.contains(under), "the layer under the line stays");
    assert!(doc.node(a).unwrap().measurements.is_empty(), "the measurement pressed is removed");
}

#[test]
fn a_press_on_a_line_counts_where_it_went_down() {
    let (mut u, under, a, on_line) = line_over_a_layer();
    // A press on the line, the pointer moving on off it within the same frame (a slow frame): the
    // press is where the button went down, as the canvas has it.
    let press_and_move = |u: &mut Ui| {
        let away = on_line + egui::vec2(12.0, 0.0);
        u.frame(vec![
            egui::Event::PointerMoved(on_line),
            egui::Event::PointerButton { pos: on_line, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
            egui::Event::PointerMoved(away),
        ]);
        u.button(on_line, false);
    };
    press_and_move(&mut u);
    let picked = u.app.ui.dev.picked.as_ref().map(|p| p.0);
    assert!(matches!(picked, Some(crate::dev_mode::Picked::Measurement(from, _, _)) if from == a), "the line is picked");
    u.key(on_line, egui::Key::Escape);
    u.frames(2, Vec::new);
    // The same just after View ▸ Measurements went off, before the canvas is drawn again: nothing
    // is picked or selected, and Delete deletes nothing.
    u.app.session.execute("view.measurements", &json!({"on": false})).unwrap();
    press_and_move(&mut u);
    assert!(u.app.ui.dev.picked.is_none());
    assert!(u.app.session.selection().is_empty(), "no layer is selected");
    u.key(on_line, egui::Key::Delete);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.contains(under), "the layer under the line stays");
    assert_eq!(doc.node(a).unwrap().measurements.len(), 1);
}

#[test]
fn a_press_on_a_callout_of_the_tab_just_left_goes_nowhere() {
    // Two files built the same way: the same page, layer and note ids.
    let mut s = Session::empty();
    let mut made = Vec::new();
    for name in ["A", "B"] {
        s.execute("file.new", &json!({"name": name})).unwrap();
        let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
        let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 120, "height": 40, "parent": f})).unwrap());
        s.execute("annotation.add", &json!({"id": b, "label": "Note", "position": {"x": 40.0, "y": 0.0}})).unwrap();
        s.execute("select.none", &json!({})).unwrap();
        made.push((s.ds().unwrap().page, b));
    }
    assert_eq!(made[0], made[1], "the same ids in both files");
    let b = made[0].1;
    let mut u = Ui::new(s);
    u.run("doc.switch", json!({"index": 0}));
    u.frames(2, Vec::new);
    let bounds = u.app.session.doc().unwrap().world_bounds(b).unwrap();
    let callout = u.app.to_screen(bounds.x1 + 40.0, bounds.y0) + egui::vec2(10.0, 10.0);
    // The other tab shows, and the press on A's callout comes before the canvas is drawn again:
    // it picks nothing in B, and Delete removes nothing there.
    u.app.session.execute("doc.switch", &json!({"index": 1})).unwrap();
    u.button(callout, true);
    u.button(callout, false);
    assert_eq!(u.app.session.doc().unwrap().name, "B");
    assert!(u.app.session.selection().is_empty());
    u.key(callout, egui::Key::Delete);
    assert!(u.app.session.docs.iter().all(|d| d.doc.node(b).is_some_and(|n| n.annotations.len() == 1)));
}

#[test]
fn a_callout_on_top_takes_the_press_when_one_under_it_just_hid() {
    let mut s = Session::new();
    let mut layer = |x: f64| {
        let f = id(&s.execute("frame.create", &json!({"x": x, "y": 0, "width": 150, "height": 400})).unwrap());
        (f, id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 100, "height": 40, "parent": f})).unwrap()))
    };
    let ((fb, b), (fd, d)) = (layer(0.0), layer(160.0));
    let mut u = Ui::new(s);
    // Both callouts at page (200, 250), one over the other.
    u.run("annotation.add", json!({"id": b, "label": "Left", "position": {"x": 80.0, "y": 160.0}}));
    u.run("annotation.add", json!({"id": d, "label": "Right", "position": {"x": -80.0, "y": 160.0}}));
    u.run("select.none", json!({}));
    u.frames(2, Vec::new);
    let at = u.app.to_screen(200.0, 250.0) + egui::vec2(10.0, 10.0);
    assert_eq!(crate::dev_mode::callouts_at(&u.app, at), 2, "they overlap");
    // A press there picks the one on top (its layer selected).
    u.button(at, true);
    u.button(at, false);
    let top = u.app.session.selection()[0];
    u.key(at, egui::Key::Escape);
    u.run("select.none", json!({}));
    u.frames(2, Vec::new);
    // The frame of the one underneath is hidden, and the press comes before the canvas is drawn
    // again: the one on top, unchanged, still takes it.
    let under = if top == b { fd } else { fb };
    u.app.session.execute("node.set", &json!({"id": under, "props": {"visible": false}})).unwrap();
    u.button(at, true);
    u.button(at, false);
    assert_eq!(u.app.session.selection(), [top]);
}

#[test]
fn a_press_on_a_callout_its_frame_just_hid_selects_nothing() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 120, "height": 40, "parent": f})).unwrap());
    let g = id(&s.execute("shape.rectangle", &json!({"x": 400, "y": 500, "width": 50, "height": 50})).unwrap());
    let mut u = Ui::new(s);
    u.run("annotation.add", json!({"id": b, "label": "Note", "position": {"x": 40.0, "y": 0.0}}));
    u.run("select.set", json!({"ids": [g]}));
    u.frames(2, Vec::new);
    let bounds = u.app.session.doc().unwrap().world_bounds(b).unwrap();
    let callout = u.app.to_screen(bounds.x1 + 40.0, bounds.y0) + egui::vec2(10.0, 10.0);
    // The frame around b is hidden, and the press on its callout comes before it is drawn again.
    u.app.session.execute("node.set", &json!({"id": f, "props": {"visible": false}})).unwrap();
    u.button(callout, true);
    u.button(callout, false);
    assert_eq!(u.app.session.selection(), [g], "the hidden layer is not selected");
    u.key(callout, egui::Key::Delete);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.contains(g), "the selected layer stays");
    assert_eq!(doc.node(b).unwrap().annotations.len(), 1);
}

#[test]
fn a_callout_the_category_filter_hides_is_not_deleted() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 120, "height": 40, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.run("annotation.addCategory", json!({"name": "Spec"}));
    u.run("annotation.add", json!({"id": b, "label": "Padding 16", "category": "Spec", "position": {"x": 40.0, "y": 0.0}}));
    u.frames(2, Vec::new);
    let bounds = u.app.session.doc().unwrap().world_bounds(b).unwrap();
    let callout = u.app.to_screen(bounds.x1 + 40.0, bounds.y0) + egui::vec2(10.0, 10.0);
    u.button(callout, true);
    u.button(callout, false);
    assert_eq!(u.app.session.selection(), [b]);
    // The Inspect tab's filter now shows only notes without a category: Delete takes neither.
    u.app.ui.dev.categories = crate::dev_mode::CategoryFilter::Uncategorized;
    u.frame(vec![]);
    u.key(callout, egui::Key::Delete);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.contains(b));
    assert_eq!(doc.node(b).unwrap().annotations.len(), 1);
}

#[test]
fn a_drag_let_go_over_a_spacing_handle_lands_there() {
    let mut s = Session::new();
    let ids: Vec<_> =
        (0..3).map(|i| id(&s.execute("shape.rectangle", &json!({"x": 100 + i * 80, "y": 100, "width": 50, "height": 60})).unwrap())).collect();
    s.execute("select.set", &json!({"ids": ids})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Design;
    u.run("devMode.addMeasurement", json!({"from": ids[0], "side": "bottom"}));
    u.frames(2, Vec::new);
    let zoom = u.app.session.ds().unwrap().view.zoom;
    let line = kept_line(&u, |_| true);
    // The spacing handle in the gap between the first two layers.
    let handle = u.app.to_screen(165.0, 130.0);
    drag(&mut u, line, handle);
    let m = &u.app.session.doc().unwrap().node(ids[0]).unwrap().measurements[0];
    let up = f64::from(line.y - handle.y) / zoom;
    assert!((m.offset + up).abs() <= 1.0, "dropped where let go: {} at zoom {zoom}", m.offset);
    assert!(!crate::dev_mode::pressing(&u.app));
}

#[test]
fn callouts_far_off_screen_stack_without_stalling() {
    let card = |y: f32| egui::Rect::from_min_size(egui::pos2(0.0, y), egui::vec2(220.0, 30.0));
    // So far up that a card's height and the gap round away.
    let r = crate::dev_mode::stack_below(&[card(-9.0e8)], card(-9.0e8), f32::INFINITY);
    assert!(r.min.y >= -9.0e8);
    // Near the view it still moves below.
    assert!(crate::dev_mode::stack_below(&[card(0.0)], card(0.0), f32::INFINITY).min.y > 30.0);
}

#[test]
fn a_dense_stack_of_callouts_stops_below_the_view() {
    let card = |y: f32| egui::Rect::from_min_size(egui::pos2(0.0, y), egui::vec2(220.0, 30.0));
    // Callouts filling the view (down to 600) and far on below it.
    let placed: Vec<_> = (0..2000).map(|i| card(i as f32 * 36.0)).collect();
    let r = crate::dev_mode::stack_below(&placed, card(0.0), 600.0);
    assert!(r.min.y > 600.0, "below the view");
    assert!(r.min.y < placed[100].min.y, "not below the whole stack");
}

#[test]
fn a_secondary_press_elsewhere_lends_no_position_to_a_primary_one() {
    let (mut u, under, a, on_line) = line_over_a_layer();
    // A right press away from the line, then a left press on it, sent in one frame (egui may hand
    // the second to the next): the left one picks the measurement, not the layer under it.
    let away = on_line + egui::vec2(60.0, 0.0);
    let press = |pos, button| egui::Event::PointerButton { pos, button, pressed: true, modifiers: Default::default() };
    u.frame(vec![
        egui::Event::PointerMoved(away),
        press(away, egui::PointerButton::Secondary),
        egui::Event::PointerMoved(on_line),
        press(on_line, egui::PointerButton::Primary),
    ]);
    u.frame(vec![
        egui::Event::PointerButton { pos: on_line, button: egui::PointerButton::Secondary, pressed: false, modifiers: Default::default() },
        egui::Event::PointerButton { pos: on_line, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() },
    ]);
    let picked = u.app.ui.dev.picked.as_ref().map(|p| p.0);
    assert!(matches!(picked, Some(crate::dev_mode::Picked::Measurement(from, _, _)) if from == a), "the line is picked");
    assert!(u.app.session.selection().is_empty(), "no layer is selected");
    u.key(on_line, egui::Key::Delete);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.contains(under), "the layer under the line stays");
}

#[test]
fn the_measurement_tool_starts_a_new_one_on_an_edge_already_measured() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80, "parent": f})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 240, "y": 220, "width": 80, "height": 80, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    // A's width, kept along its top edge.
    u.run("devMode.addMeasurement", json!({"from": a, "side": "top"}));
    u.run("select.none", json!({}));
    u.frames(2, Vec::new);
    let kept = u.app.session.doc().unwrap().node(a).unwrap().measurements[0].clone();
    let line = kept_line(&u, |_| true);
    assert!(crate::dev_mode::saved_lines(&u.app).count() > 0);
    // With the Measurement tool, a drag from that edge to b measures anew.
    u.run("tool.measure", json!({}));
    u.frames(2, Vec::new);
    let to = u.app.to_screen(280.0, 260.0);
    u.button(line, true);
    u.frame(vec![egui::Event::PointerMoved(line + egui::vec2(20.0, 0.0))]);
    assert!(!crate::dev_mode::pressing(&u.app), "past the slop, the kept one is let go");
    assert!(u.app.canvas.tool_dragging(), "and the tool has the drag");
    u.frame(vec![egui::Event::PointerMoved(to)]);
    u.button(to, false);
    u.frames(2, Vec::new);
    let doc = u.app.session.doc().unwrap();
    let all = &doc.node(a).unwrap().measurements;
    assert_eq!(all[0], kept, "the kept one is unchanged");
    assert!(all.len() + doc.node(b).unwrap().measurements.len() > 1, "a new one is kept");
    // The tool still chosen, a right-click on the new one's line opens its menu, not the canvas's,
    // and leaves the selection as it was.
    assert_eq!(u.app.session.tool.tool, figcraft_engine::ToolId::Measure);
    let (a_end, b_end) = crate::dev_mode::saved_lines(&u.app)
        .find(|(l, g)| g.label.is_some() && !matches!(l.what, crate::dev_mode::Picked::Measurement(from, 0, _) if from == a))
        .map(|(_, g)| (u.app.to_screen(g.x0, g.y0), u.app.to_screen(g.x1, g.y1)))
        .expect("the new one's line");
    // Pressed 4 points off a quarter of the way along the line (inside its reach), let go 2 points
    // further off (outside it, still a click).
    let off = (b_end - a_end).normalized().rot90();
    let along = a_end + (b_end - a_end) * 0.25;
    let (down_at, up_at) = (along + off * 4.0, along + off * 6.0);
    let selected = u.app.session.selection();
    let right = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() };
    u.frame(vec![egui::Event::PointerMoved(down_at), right(down_at, true)]);
    u.frame(vec![egui::Event::PointerMoved(up_at), right(up_at, false)]);
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    assert!(crate::live_tests::has_text(&shapes, "Remove measurement"), "its menu is open");
    assert!(u.app.ui.context_menu.is_none(), "the canvas's menu is not");
    assert_eq!(u.app.session.selection(), selected, "the selection is unchanged");
}

#[test]
fn a_measurement_dragged_from_a_kept_one_starts_where_it_was_pressed_though_the_view_moved() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80, "parent": f})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 240, "y": 220, "width": 80, "height": 80, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.run("devMode.addMeasurement", json!({"from": a, "side": "top"}));
    u.run("select.none", json!({}));
    u.run("tool.measure", json!({}));
    u.frames(2, Vec::new);
    let line = kept_line(&u, |_| true);
    u.button(line, true);
    // The view pans before the drag passes the slop.
    if let Ok(ds) = u.app.session.ds_mut() {
        ds.view.cx -= 200.0 / ds.view.zoom;
        ds.revision += 1;
    }
    u.frame(vec![]);
    let to = u.app.to_screen(280.0, 260.0);
    u.frame(vec![egui::Event::PointerMoved(line + (to - line) * 0.5)]);
    u.frame(vec![egui::Event::PointerMoved(to)]);
    u.button(to, false);
    u.frames(2, Vec::new);
    let doc = u.app.session.doc().unwrap();
    let kept: Vec<_> = [a, b, f].into_iter().flat_map(|n| doc.node(n).unwrap().measurements.iter().map(move |m| (n, m.to))).collect();
    assert!(kept.iter().any(|&(from, to)| (from == a && to == Some(b)) || (from == b && to == Some(a))), "between a and b: {kept:?}");
}

#[test]
fn a_measurement_dragged_from_a_kept_one_starts_on_what_it_was_pressed_on_though_the_view_zoomed() {
    let mut s = Session::new();
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 240, "y": 220, "width": 80, "height": 80})).unwrap());
    let mut u = Ui::new(s);
    u.run("view.zoom100", json!({}));
    // A's width, kept just above its top: within reach of a at 100%, out of it at 200%.
    u.run("devMode.addMeasurement", json!({"from": a, "side": "top"}));
    u.run("devMode.editMeasurement", json!({"from": a, "index": 0, "offset": -1.5}));
    u.run("select.none", json!({}));
    u.run("tool.measure", json!({}));
    u.frames(2, Vec::new);
    assert_eq!(u.app.session.ds().unwrap().view.zoom, 1.0);
    let line = kept_line(&u, |_| true);
    let page = u.app.to_page(line);
    assert!(page.y < 60.0 && page.y > 58.0, "{page:?}");
    u.button(line, true);
    // The view zooms in on that spot before the drag passes the slop.
    if let Ok(ds) = u.app.session.ds_mut() {
        ds.view.zoom = 2.0;
        ds.revision += 1;
    }
    u.frame(vec![]);
    let to = u.app.to_screen(280.0, 260.0);
    u.frame(vec![egui::Event::PointerMoved(u.app.to_screen(page.x, page.y) + (to - u.app.to_screen(page.x, page.y)) * 0.5)]);
    u.frame(vec![egui::Event::PointerMoved(to)]);
    u.button(to, false);
    u.frames(2, Vec::new);
    let doc = u.app.session.doc().unwrap();
    let kept: Vec<_> = [a, b].into_iter().flat_map(|n| doc.node(n).unwrap().measurements.iter().map(move |m| (n, m.to))).collect();
    assert!(kept.contains(&(a, Some(b))), "from a to b: {kept:?}");
}

#[test]
fn a_click_on_a_measurement_along_a_layer_edge_picks_it_for_delete() {
    let mut s = Session::new();
    let keep = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 300, "width": 80, "height": 80})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80})).unwrap());
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Design;
    // A's width, kept along its top edge, where the Measurement tool would also measure a.
    u.run("devMode.addMeasurement", json!({"from": a, "side": "top"}));
    u.run("select.set", json!({"ids": [keep]}));
    u.run("tool.measure", json!({}));
    u.frames(2, Vec::new);
    let line = kept_line(&u, |_| true);
    u.button(line, true);
    u.button(line, false);
    u.frames(2, Vec::new);
    assert_eq!(u.app.session.tool.tool, figcraft_engine::ToolId::Measure);
    key_press(&mut u, egui::Key::Delete, egui::Modifiers::NONE);
    u.frames(2, Vec::new);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.node(a).unwrap().measurements.is_empty(), "the measurement is removed");
    assert!(doc.contains(keep) && doc.contains(a), "no layer is");
}

/// Layers `c` and `d` behind an unfilled frame `g` (a plain pick takes `g`, Cmd/Ctrl the layer
/// behind it), `a` outside it, and `c`'s width kept along its top edge; the Measurement tool chosen.
/// Returns the UI, `[a, c, d, g]` and a point on the kept line.
fn kept_line_behind_a_frame() -> (Ui, [NodeId; 4], egui::Pos2) {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80, "parent": f})).unwrap());
    let c = id(&s.execute("shape.rectangle", &json!({"x": 240, "y": 240, "width": 60, "height": 60, "parent": f})).unwrap());
    let d = id(&s.execute("shape.rectangle", &json!({"x": 310, "y": 310, "width": 40, "height": 40, "parent": f})).unwrap());
    let g =
        id(&s.execute("frame.create", &json!({"x": 200, "y": 200, "width": 160, "height": 160, "parent": f, "props": {"fill": "none"}})).unwrap());
    let mut u = Ui::new(s);
    u.run("devMode.addMeasurement", json!({"from": c, "side": "top"}));
    u.run("select.none", json!({}));
    u.run("tool.measure", json!({}));
    u.frames(2, Vec::new);
    let line = kept_line(&u, |_| true);
    (u, [a, c, d, g], line)
}

/// The measurements kept in `u`'s file other than the first one on `c`: (from, to) for each.
fn new_measurements(u: &Ui, layers: [NodeId; 4]) -> Vec<(NodeId, Option<NodeId>)> {
    let doc = u.app.session.doc().unwrap();
    let c = layers[1];
    layers
        .into_iter()
        .flat_map(|n| doc.node(n).unwrap().measurements.iter().enumerate().filter(move |(k, _)| n != c || *k > 0).map(move |(_, m)| (n, m.to)))
        .collect()
}

#[test]
fn a_measurement_dragged_from_a_kept_one_starts_as_it_was_pressed() {
    let (mut u, layers, line) = kept_line_behind_a_frame();
    let [_, c, _, g] = layers;
    let cmd = egui::Modifiers::COMMAND;
    let button = |pos, pressed, modifiers| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
    // Pressed with Cmd/Ctrl (the layer behind the frame), let go of it before the drag passes the slop.
    u.frame(vec![egui::Event::ModifiersChanged(cmd), egui::Event::PointerMoved(line), button(line, true, cmd)]);
    u.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE), egui::Event::PointerMoved(line + egui::vec2(1.0, 0.0))]);
    let on_a = u.app.to_screen(100.0, 100.0);
    u.frame(vec![egui::Event::PointerMoved(line + egui::vec2(-30.0, -30.0))]);
    u.frame(vec![egui::Event::PointerMoved(on_a)]);
    u.frame(vec![button(on_a, false, egui::Modifiers::NONE)]);
    u.frames(2, Vec::new);
    let kept = new_measurements(&u, layers);
    assert!(kept.iter().any(|&(from, to)| from == c || to == Some(c)), "from the layer pressed: {kept:?}");
    assert!(!kept.iter().any(|&(from, to)| from == g || to == Some(g)), "not the frame over it: {kept:?}");
}

#[test]
fn a_measurement_dragged_from_a_kept_one_and_let_go_at_once_ends_as_it_was_let_go() {
    let (mut u, [a, c, d, g], line) = kept_line_behind_a_frame();
    let cmd = egui::Modifiers::COMMAND;
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: cmd };
    u.frame(vec![egui::Event::ModifiersChanged(cmd), egui::Event::PointerMoved(line), button(line, true)]);
    // Let go over d with Cmd/Ctrl (the layer behind the frame), the first move past the slop, and
    // Cmd/Ctrl let go too before the frame ends.
    let on_d = u.app.to_screen(330.0, 330.0);
    u.frame(vec![
        egui::Event::ModifiersChanged(cmd),
        egui::Event::PointerMoved(on_d),
        button(on_d, false),
        egui::Event::ModifiersChanged(egui::Modifiers::NONE),
    ]);
    u.frames(2, Vec::new);
    let kept = new_measurements(&u, [a, c, d, g]);
    assert!(kept.iter().any(|&(from, to)| from == d || to == Some(d)), "to the layer let go over: {kept:?}");
    assert!(!kept.iter().any(|&(from, to)| from == g || to == Some(g)), "not the frame over it: {kept:?}");
}

#[test]
fn a_press_on_a_kept_measurement_goes_to_no_tool_chosen_while_it_is_held() {
    let (mut u, layers, line) = kept_line_behind_a_frame();
    let before = u.app.session.doc().unwrap().clone();
    u.button(line, true);
    // Another tool chosen while the button is held, then a drag.
    u.run("tool.rectangle", json!({}));
    for by in [1.0, 30.0, 60.0] {
        u.frame(vec![egui::Event::PointerMoved(line + egui::vec2(by, by))]);
    }
    u.button(line + egui::vec2(60.0, 60.0), false);
    u.frames(2, Vec::new);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.nodes().count(), before.nodes().count(), "nothing is drawn");
    assert!(new_measurements(&u, layers).is_empty(), "nothing is measured");
    assert_eq!(doc.node(layers[1]).unwrap().measurements, before.node(layers[1]).unwrap().measurements, "the kept one stays");
}

#[test]
fn a_press_on_a_kept_measurement_is_tested_with_the_modifiers_it_went_down_with() {
    // An unfilled frame in a group, its width kept along its top edge: a plain press there starts
    // from the frame, while with Cmd/Ctrl (into the group) nothing is under it.
    let mut s = Session::new();
    let r = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80})).unwrap());
    let g = id(&s.execute("frame.create", &json!({"x": 200, "y": 200, "width": 160, "height": 160, "props": {"fill": "none"}})).unwrap());
    s.execute("object.group", &json!({"ids": [r, g]})).unwrap();
    let mut u = Ui::new(s);
    u.run("devMode.addMeasurement", json!({"from": g, "side": "top"}));
    u.run("select.none", json!({}));
    u.run("tool.measure", json!({}));
    u.frames(2, Vec::new);
    let kept = u.app.session.doc().unwrap().node(g).unwrap().measurements[0].clone();
    let line = kept_line(&u, |_| true);
    // Cmd/Ctrl held as the frame ends, but not (as a key event before the press says) when the
    // button went down; then a drag to r with Cmd/Ctrl held.
    let (cmd, none) = (egui::Modifiers::COMMAND, egui::Modifiers::NONE);
    u.frame(vec![egui::Event::ModifiersChanged(cmd)]);
    u.frame(vec![
        egui::Event::Key { key: egui::Key::F13, physical_key: None, pressed: false, repeat: false, modifiers: none },
        egui::Event::PointerMoved(line),
        egui::Event::PointerButton { pos: line, button: egui::PointerButton::Primary, pressed: true, modifiers: none },
    ]);
    let on_r = u.app.to_screen(100.0, 100.0);
    for to in [line + egui::vec2(-30.0, -30.0), on_r] {
        u.frame(vec![egui::Event::ModifiersChanged(cmd), egui::Event::PointerMoved(to)]);
    }
    u.frame(vec![egui::Event::PointerButton { pos: on_r, button: egui::PointerButton::Primary, pressed: false, modifiers: cmd }]);
    u.frames(2, Vec::new);
    let doc = u.app.session.doc().unwrap();
    let all = &doc.node(g).unwrap().measurements;
    assert_eq!(all[0], kept, "the kept one is not moved");
    assert!(all.len() + doc.node(r).unwrap().measurements.len() > 1, "a new one is measured from the frame: {all:?}");
}

#[test]
fn a_drag_from_a_kept_measurement_let_go_off_the_canvas_measures_as_it_was_let_go() {
    // Past the slop on the canvas, over a, then let go off the canvas: in one frame, or the move a
    // frame before.
    let [batched, split] = [true, false].map(|batched| {
        let (mut u, layers, line) = kept_line_behind_a_frame();
        let kept = u.app.session.doc().unwrap().node(layers[1]).unwrap().measurements[0].clone();
        u.button(line, true);
        let on_a = u.app.to_screen(100.0, 100.0);
        let off = egui::pos2(u.app.canvas.rect.left() - 40.0, on_a.y);
        let up = egui::Event::PointerButton { pos: off, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() };
        if batched {
            u.frame(vec![egui::Event::PointerMoved(on_a), egui::Event::PointerMoved(off), up]);
        } else {
            u.frame(vec![egui::Event::PointerMoved(on_a)]);
            u.frame(vec![egui::Event::PointerMoved(off), up]);
        }
        u.frames(2, Vec::new);
        assert!(!crate::dev_mode::pressing(&u.app));
        assert_eq!(u.app.session.doc().unwrap().node(layers[1]).unwrap().measurements[0], kept, "the kept one stays where it was");
        // One new measurement: from the frame pressed on (a plain press over c's edge in it) to the
        // layer around it, as let go over nothing; not to a, passed on the way.
        let doc = u.app.session.doc().unwrap();
        let g = layers[3];
        let around = doc.node(g).unwrap().parent;
        assert_eq!(new_measurements(&u, layers), [(g, around)], "batched: {batched}");
        layers.map(|n| doc.node(n).unwrap().measurements.clone())
    });
    assert_eq!(batched, split, "the same measurements however the input came");
}

#[test]
fn a_click_on_a_new_measurement_across_empty_canvas_picks_it_for_delete() {
    let mut s = Session::new();
    let keep = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 300, "width": 80, "height": 80})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 260, "y": 60, "width": 80, "height": 80})).unwrap());
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Design;
    u.run("select.set", json!({"ids": [keep]}));
    u.run("tool.measure", json!({}));
    u.frames(2, Vec::new);
    // From a's right side to b's left, across the empty canvas between them.
    let (from, to) = (u.app.to_screen(158.0, 100.0), u.app.to_screen(262.0, 100.0));
    drag(&mut u, from, to);
    u.frames(2, Vec::new);
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().measurements.len(), 1, "kept");
    assert_eq!(u.app.session.selection(), vec![keep], "the selection is as it was");
    // A click on its line, in the gap and away from its label, with the tool still chosen.
    let on_line = u.app.to_screen(180.0, 100.0);
    u.button(on_line, true);
    u.button(on_line, false);
    u.frames(2, Vec::new);
    assert_eq!(u.app.session.tool.tool, figcraft_engine::ToolId::Measure);
    key_press(&mut u, egui::Key::Delete, egui::Modifiers::NONE);
    u.frames(2, Vec::new);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.node(a).unwrap().measurements.is_empty(), "the measurement is removed");
    assert!(doc.contains(keep) && doc.contains(a) && doc.contains(b), "no layer is");
}

#[test]
fn a_new_measurement_ends_on_the_layer_it_was_let_go_over() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80, "parent": f})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 240, "y": 220, "width": 80, "height": 80, "parent": f})).unwrap());
    let c = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 300, "width": 80, "height": 80, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.run("select.none", json!({}));
    u.run("tool.measure", json!({}));
    u.frames(2, Vec::new);
    let (on_a, on_b, on_c) = (u.app.to_screen(100.0, 100.0), u.app.to_screen(280.0, 260.0), u.app.to_screen(80.0, 340.0));
    u.button(on_a, true);
    u.frame(vec![egui::Event::PointerMoved(on_a + egui::vec2(20.0, 20.0))]);
    // Let go over b, and on over c before the frame ends.
    u.frame(vec![
        egui::Event::PointerMoved(on_b),
        egui::Event::PointerButton { pos: on_b, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() },
        egui::Event::PointerMoved(on_c),
    ]);
    u.frames(2, Vec::new);
    let doc = u.app.session.doc().unwrap();
    let kept: Vec<_> = [a, b, c].into_iter().flat_map(|n| doc.node(n).unwrap().measurements.iter().map(move |m| (n, m.to))).collect();
    let ends_on = |x| kept.iter().any(|&(from, to)| from == x || to == Some(x));
    assert!(ends_on(b), "kept between a and b: {kept:?}");
    assert!(!ends_on(c), "c, where the pointer went after, is not measured: {kept:?}");
}

#[test]
fn a_new_measurement_keeps_the_modifiers_held_when_it_was_let_go() {
    measure_with_cmd_let_go_after_the_button(false);
}

#[test]
fn a_new_measurement_let_go_while_panning_keeps_where_and_how_it_was_let_go() {
    measure_with_cmd_let_go_after_the_button(true);
}

#[test]
fn a_new_measurement_let_go_while_panning_ends_where_it_was_let_go_however_the_pointer_moves_on() {
    measure_let_go_while_panning(false);
}

#[test]
fn a_new_measurement_let_go_while_panning_ends_where_it_was_let_go_though_the_pointer_leaves_the_canvas() {
    measure_let_go_while_panning(true);
}

/// A Measurement tool drag from a to c, let go over c while the middle button pans, the pan having
/// moved since the last frame and the pointer moving on before the frame ends (`leave`: off the
/// canvas): kept between a and c.
fn measure_let_go_while_panning(leave: bool) {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80, "parent": f})).unwrap());
    let c = id(&s.execute("shape.rectangle", &json!({"x": 240, "y": 240, "width": 60, "height": 60, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.run("select.none", json!({}));
    u.run("tool.measure", json!({}));
    u.frames(2, Vec::new);
    let (on_a, on_c) = (u.app.to_screen(100.0, 100.0), u.app.to_screen(270.0, 270.0));
    let button = |pos, button, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
    u.button(on_a, true);
    u.frame(vec![egui::Event::PointerMoved(on_a + egui::vec2(20.0, 20.0))]);
    u.frame(vec![egui::Event::PointerMoved(on_c)]);
    u.frame(vec![button(on_c, egui::PointerButton::Middle, true)]);
    assert!(u.app.canvas.panning(), "panning");
    // The pan moves on (c with the pointer)...
    u.frame(vec![egui::Event::PointerMoved(on_c + egui::vec2(100.0, 0.0))]);
    // ...back, let go over c there, and the pointer (the pan with it) on past it before the frame
    // ends.
    let then = if leave { egui::pos2(u.app.canvas.rect.right() + 40.0, on_c.y) } else { on_c - egui::vec2(150.0, 150.0) };
    u.frame(vec![egui::Event::PointerMoved(on_c), button(on_c, egui::PointerButton::Primary, false), egui::Event::PointerMoved(then)]);
    u.frame(vec![button(then, egui::PointerButton::Middle, false)]);
    u.frames(2, Vec::new);
    let doc = u.app.session.doc().unwrap();
    let kept: Vec<_> = [a, c, f].into_iter().flat_map(|n| doc.node(n).unwrap().measurements.iter().map(move |m| (n, m.to))).collect();
    assert!(kept.iter().any(|&(from, to)| (from == a && to == Some(c)) || (from == c && to == Some(a))), "between a and c: {kept:?}");
}

/// A Measurement tool drag with Cmd/Ctrl held, let go over a layer behind an unfilled frame with
/// Cmd/Ctrl let go after the button in the same frame (`pan`: while the middle button pans, held
/// still over that layer): kept to the layer, not the frame.
fn measure_with_cmd_let_go_after_the_button(pan: bool) {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80, "parent": f})).unwrap());
    // A layer, and an unfilled frame over it: a plain pick takes the frame, Cmd/Ctrl the layer
    // behind it.
    let c = id(&s.execute("shape.rectangle", &json!({"x": 240, "y": 240, "width": 60, "height": 60, "parent": f})).unwrap());
    let g =
        id(&s.execute("frame.create", &json!({"x": 200, "y": 200, "width": 160, "height": 160, "parent": f, "props": {"fill": "none"}})).unwrap());
    let mut u = Ui::new(s);
    u.run("select.none", json!({}));
    u.run("tool.measure", json!({}));
    u.frames(2, Vec::new);
    let (on_a, on_c) = (u.app.to_screen(100.0, 100.0), u.app.to_screen(270.0, 270.0));
    let cmd = egui::Modifiers::COMMAND;
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: cmd };
    // Held down with Cmd/Ctrl (the layer behind the frame, not the frame)...
    u.frame(vec![egui::Event::ModifiersChanged(cmd), egui::Event::PointerMoved(on_a), button(on_a, true)]);
    u.frame(vec![egui::Event::ModifiersChanged(cmd), egui::Event::PointerMoved(on_a + egui::vec2(20.0, 20.0))]);
    let middle = |pressed| egui::Event::PointerButton { pos: on_c, button: egui::PointerButton::Middle, pressed, modifiers: cmd };
    if pan {
        // Over that layer, the middle button starts a pan (the pointer still: the view stays).
        u.frame(vec![egui::Event::ModifiersChanged(cmd), egui::Event::PointerMoved(on_c)]);
        u.frame(vec![egui::Event::ModifiersChanged(cmd), middle(true)]);
        assert!(u.app.canvas.panning(), "panning");
    }
    // ...let go over that layer, and Cmd/Ctrl let go too before the frame ends.
    u.frame(vec![
        egui::Event::ModifiersChanged(cmd),
        egui::Event::PointerMoved(on_c),
        button(on_c, false),
        egui::Event::ModifiersChanged(egui::Modifiers::NONE),
    ]);
    if pan {
        u.frame(vec![middle(false)]);
    }
    u.frames(2, Vec::new);
    let doc = u.app.session.doc().unwrap();
    let kept: Vec<_> = [a, g, c].into_iter().flat_map(|n| doc.node(n).unwrap().measurements.iter().map(move |m| (n, m.to))).collect();
    assert!(kept.iter().any(|&(from, to)| from == c || to == Some(c)), "kept to the layer behind: {kept:?}");
    assert!(!kept.iter().any(|&(from, to)| from == g || to == Some(g)), "not to the frame over it: {kept:?}");
}

#[test]
fn a_callout_dragged_past_its_reach_shows_and_lands_at_its_edge() {
    let mut s = Session::new();
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 120, "height": 40})).unwrap());
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Design;
    u.run("annotation.add", json!({"id": b, "label": "Note", "position": {"x": 40.0, "y": 0.0}}));
    u.run("select.none", json!({}));
    // Zoomed far out: a short drag covers more than a note's place may be off its layer.
    if let Ok(ds) = u.app.session.ds_mut() {
        ds.view.zoom = 0.001;
        ds.revision += 1;
    }
    u.frames(2, Vec::new);
    let bounds = u.app.session.doc().unwrap().world_bounds(b).unwrap();
    let callout = u.app.to_screen(bounds.x1 + 40.0, bounds.y0) + egui::vec2(10.0, 10.0);
    assert_eq!(crate::dev_mode::callouts_at(&u.app, callout), 1, "the callout is there");
    let to = callout + egui::vec2(400.0, 0.0);
    u.button(callout, true);
    for x in [100.0, 400.0] {
        u.frame(vec![egui::Event::PointerMoved(callout + egui::vec2(x, 0.0))]);
    }
    u.frame(vec![]);
    assert_eq!(crate::dev_mode::callouts_at(&u.app, to), 0, "the drag shows it stopped at its reach");
    u.button(to, false);
    u.frames(2, Vec::new);
    let at = u.app.session.doc().unwrap().node(b).unwrap().annotations[0].position.expect("placed");
    assert_eq!(at[0], figcraft_engine::annotations::MAX_POSITION, "dropped there too, not put back");
}

#[test]
fn a_shape_tool_draws_over_a_callout() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let b = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 90, "width": 120, "height": 40, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Design;
    u.run("annotation.add", json!({"id": b, "label": "Note", "position": {"x": 40.0, "y": 0.0}}));
    u.run("select.none", json!({}));
    u.frames(2, Vec::new);
    let bounds = u.app.session.doc().unwrap().world_bounds(b).unwrap();
    let callout = u.app.to_screen(bounds.x1 + 40.0, bounds.y0) + egui::vec2(10.0, 10.0);
    assert_eq!(crate::dev_mode::callouts_at(&u.app, callout), 1, "the callout is there");
    let count = |u: &Ui| u.app.session.doc().unwrap().nodes().count();
    let before = count(&u);
    u.run("tool.rectangle", json!({}));
    drag(&mut u, callout, callout + egui::vec2(60.0, 60.0));
    assert_eq!(count(&u), before + 1, "a rectangle is drawn");
    assert!(u.app.session.doc().unwrap().node(b).unwrap().annotations[0].position == Some([40.0, 0.0]), "the callout stays");
}

#[test]
fn a_drag_let_go_over_a_comment_pin_lands_there() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.run("devMode.addMeasurement", json!({"from": a, "side": "left"}));
    u.run("view.comments", json!({"on": true}));
    u.frames(2, Vec::new);
    let zoom = u.app.session.ds().unwrap().view.zoom;
    let line = kept_line(&u, |_| true);
    let drop = line + egui::vec2(60.0, 0.0);
    // A comment pin just where the measurement is let go.
    let pin = u.app.to_page(drop + egui::vec2(-5.0, 5.0));
    u.run("comment.add", json!({"x": pin.x, "y": pin.y, "text": "Here", "author": "You"}));
    u.frames(2, Vec::new);
    drag(&mut u, line, drop);
    let m = &u.app.session.doc().unwrap().node(a).unwrap().measurements[0];
    assert!((m.offset - 60.0 / zoom).abs() <= 1.0, "dropped where let go: {} at zoom {zoom}", m.offset);
    assert!(!crate::dev_mode::pressing(&u.app));
}

#[test]
fn the_label_field_opens_over_the_label_double_clicked() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.run("devMode.addMeasurement", json!({"from": a}));
    u.run("select.none", json!({}));
    u.frames(2, Vec::new);
    // The last of its labelled lines, not the first.
    let lines: Vec<_> = crate::dev_mode::saved_lines(&u.app).filter(|(_, g)| g.label.is_some()).map(|(l, g)| (l.line, g.clone())).collect();
    let (line, g) = lines.last().cloned().unwrap();
    assert!(line > lines[0].0);
    let at = u.app.to_screen((g.x0 + g.x1) / 2.0, (g.y0 + g.y1) / 2.0);
    for pressed in [true, false, true, false] {
        u.button(at, pressed);
    }
    assert_eq!(crate::dev_mode::label_line(&u.app), Some(line));
}

#[test]
fn closing_the_label_field_keeps_a_label_changed_elsewhere_meanwhile() {
    let mut s = Session::new();
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80})).unwrap());
    let mut u = Ui::new(s);
    u.run("devMode.addMeasurement", json!({"from": a, "side": "top", "label": "Old"}));
    u.run("select.none", json!({}));
    u.frames(2, Vec::new);
    let empty = u.app.canvas.rect.right_bottom() - egui::vec2(6.0, 6.0);
    let label = |u: &Ui| u.app.session.doc().unwrap().node(a).unwrap().measurements[0].label.clone();
    for typed in [false, true] {
        // Opened by a double-click on the label (past the last click's double-click time), typed
        // in or not...
        u.frames(40, Vec::new);
        let at = crate::dev_mode::first_label(&u.app).expect("a label drawn");
        for pressed in [true, false, true, false] {
            u.button(at, pressed);
        }
        u.frames(2, Vec::new);
        assert!(crate::dev_mode::label_line(&u.app).is_some(), "the label field is open ({typed})");
        if typed {
            u.frame(vec![egui::Event::Text(" mine".into())]);
        }
        // ...the label changed elsewhere, then a click away closes the field.
        let newer = format!("Newer {typed}");
        u.app.session.execute("devMode.editMeasurement", &json!({"from": a, "index": 0, "label": newer})).unwrap();
        u.frame(vec![]);
        u.button(empty, true);
        u.button(empty, false);
        u.frames(2, Vec::new);
        assert!(crate::dev_mode::label_line(&u.app).is_none(), "closed ({typed})");
        assert_eq!(label(&u).as_deref(), Some(newer.as_str()), "the newer label stays ({typed})");
    }
}

#[test]
fn a_drag_let_go_off_the_canvas_lands_where_it_left_it() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.run("devMode.addMeasurement", json!({"from": a, "side": "left"}));
    u.frames(2, Vec::new);
    let zoom = u.app.session.ds().unwrap().view.zoom;
    let line = kept_line(&u, |_| true);
    u.button(line, true);
    // Two places on the canvas, the second the last: the drop is there, not at the first.
    u.frame(vec![egui::Event::PointerMoved(line + egui::vec2(80.0, 0.0))]);
    u.frame(vec![egui::Event::PointerMoved(line + egui::vec2(30.0, 0.0))]);
    // Out over the panel on the left, and let go there.
    let outside = egui::pos2(u.app.canvas.rect.min.x - 20.0, line.y);
    u.frame(vec![egui::Event::PointerMoved(outside)]);
    u.button(outside, false);
    u.frames(2, Vec::new);
    let m = &u.app.session.doc().unwrap().node(a).unwrap().measurements[0];
    assert!((m.offset - 30.0 / zoom).abs() <= 1.0, "kept where the pointer last was on the canvas: {} at zoom {zoom}", m.offset);
    assert!(!crate::dev_mode::pressing(&u.app));
}

#[test]
fn a_drag_let_go_off_the_canvas_ends_even_when_the_pointer_comes_back_over_a_pin() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80, "parent": f})).unwrap());
    let mut u = Ui::new(s);
    u.run("devMode.addMeasurement", json!({"from": a, "side": "left"}));
    u.run("view.comments", json!({"on": true}));
    u.frames(2, Vec::new);
    let zoom = u.app.session.ds().unwrap().view.zoom;
    let line = kept_line(&u, |_| true);
    // A comment pin just inside the canvas's left edge, level with the line.
    let back = egui::pos2(u.app.canvas.rect.min.x + 12.0, line.y + 40.0);
    let pin = u.app.to_page(back + egui::vec2(-5.0, 5.0));
    u.run("comment.add", json!({"x": pin.x, "y": pin.y, "text": "Here", "author": "You"}));
    u.frames(2, Vec::new);
    u.button(line, true);
    u.frame(vec![egui::Event::PointerMoved(line + egui::vec2(10.0, 0.0))]);
    u.frame(vec![egui::Event::PointerMoved(line + egui::vec2(20.0, 0.0))]);
    // In one frame: on to 30 points along, out over the panel on the left and let go there, and
    // back over the pin.
    let outside = egui::pos2(u.app.canvas.rect.min.x - 20.0, line.y);
    u.frame(vec![
        egui::Event::PointerMoved(line + egui::vec2(30.0, 0.0)),
        egui::Event::PointerMoved(outside),
        egui::Event::PointerButton { pos: outside, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() },
        egui::Event::PointerMoved(back),
    ]);
    assert!(!crate::dev_mode::pressing(&u.app), "the drag is over");
    // A later move takes nothing along.
    u.frame(vec![egui::Event::PointerMoved(line + egui::vec2(90.0, 0.0))]);
    u.frames(2, Vec::new);
    let m = &u.app.session.doc().unwrap().node(a).unwrap().measurements[0];
    assert!((m.offset - 30.0 / zoom).abs() <= 1.0, "kept where it last was on the canvas: {} at zoom {zoom}", m.offset);
}

/// A file dropped with its contents and no file on disk.
#[derive(Debug)]
pub(crate) struct DroppedBytes(pub(crate) std::path::PathBuf, pub(crate) Vec<u8>);

impl egui::DroppedFile for DroppedBytes {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        Ok(self.1.clone())
    }
}

/// Hover `names` over the canvas (one frame: what it shows), then drop them there with `bytes`.
fn drop_on_canvas(u: &mut crate::layers_drag_tests::Ui, names: &[&str], bytes: &[u8]) -> Vec<egui::Shape> {
    let at = u.app.canvas.rect.center();
    let path = |n: &str| std::path::Path::new("figcraft-dev-mode-drop").join(n);
    let hovered = names.iter().map(|n| egui::HoveredFile { path: Some(path(n)), mime: String::new() }).collect();
    let out = u.frame_raw(egui::RawInput { events: vec![egui::Event::PointerMoved(at)], hovered_files: hovered, ..Default::default() });
    let files = names.iter().map(|n| std::sync::Arc::new(DroppedBytes(path(n), bytes.to_vec())) as egui::DroppedFileHandle).collect();
    u.frame_raw(egui::RawInput { events: vec![egui::Event::PointerMoved(at)], dropped_files: files, ..Default::default() });
    crate::live_tests::flat(&out.shapes)
}

#[test]
fn dev_mode_imports_no_dropped_file_into_the_design_and_says_why() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="red"/></svg>"#;
    let refusal = "Developer Mode only inspects: switch to Design (Shift+D) to edit";
    let mut u = crate::layers_drag_tests::Ui::new(Session::new());
    let layers = |u: &crate::layers_drag_tests::Ui| u.app.session.doc().unwrap().node(u.app.session.page().unwrap()).unwrap().children.len();
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.frame(vec![]);
    let s = drop_on_canvas(&mut u, &["Logo.svg", "Mark.svg"], svg);
    assert!(crate::live_tests::has_text(&s, refusal), "dragging images over the canvas says why they won't import");
    assert!(u.app.ui.pending_opens.is_empty(), "nothing waits to import");
    assert!(u.app.ui.toast.as_ref().is_some_and(|(m, _)| m == refusal));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(layers(&u), 0, "the design is unchanged");
    // A dropped document still opens as a file of its own.
    let s = drop_on_canvas(&mut u, &["Other.figcraft"], b"");
    assert!(crate::live_tests::has_text(&s, "Drop to open"));
    assert_eq!(u.app.ui.pending_opens.iter().map(|p| p.command).collect::<Vec<_>>(), ["file.open"]);
    u.app.ui.pending_opens.clear();
    // In the design the same drop imports.
    u.app.ui.right_tab = crate::RightTab::Design;
    u.frame(vec![]);
    let s = drop_on_canvas(&mut u, &["Logo.svg"], svg);
    assert!(crate::live_tests::has_text(&s, "Drop to import"));
    assert_eq!(u.app.ui.pending_opens.iter().map(|p| p.command).collect::<Vec<_>>(), ["file.import"]);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(layers(&u), 1, "the image is imported");
}

#[test]
fn dev_mode_assets_panel_places_and_applies_nothing() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 80, "height": 40, "name": "Card"})).unwrap());
    s.execute("component.create", &json!({"ids": [f]})).unwrap();
    s.execute("style.create", &json!({"type": "paint", "name": "Brand", "value": [{"type": "solid", "color": "#0D99FF"}]})).unwrap();
    let r = id(&s.execute("shape.rectangle", &json!({"x": 200, "y": 0, "width": 40, "height": 40})).unwrap());
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.right_tab = crate::RightTab::Inspect;
    let instances = |u: &crate::layers_drag_tests::Ui| {
        u.app.session.doc().unwrap().nodes().filter(|n| matches!(n.kind, figcraft_doc::NodeKind::Instance { .. })).count()
    };
    let styled = |u: &crate::layers_drag_tests::Ui| u.app.session.doc().unwrap().node(r).is_some_and(|n| n.styles.fill.is_some());
    let click = |u: &mut crate::layers_drag_tests::Ui, text: &str| {
        let s = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
        let at = crate::live_tests::text_center(&s, text);
        u.button(at, true);
        u.button(at, false);
        u.frame(vec![]);
    };
    click(&mut u, "Card");
    click(&mut u, "Brand");
    let s = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    let (tile, canvas) = (crate::live_tests::text_center(&s, "Card"), u.app.canvas.rect.center());
    u.drag_to(tile, canvas);
    u.button(canvas, false);
    u.frame(vec![]);
    assert_eq!(instances(&u), 0, "a click on a component, or a drag onto the canvas, places no instance");
    assert!(!styled(&u), "a click on a style doesn't apply it");
    assert!(u.app.ui.toast.as_ref().is_some_and(|(m, _)| m.contains("Shift+D")));
    // In the design both edit.
    u.app.ui.right_tab = crate::RightTab::Design;
    click(&mut u, "Card");
    assert_eq!(instances(&u), 1);
    u.drag_to(tile, canvas);
    u.button(canvas, false);
    u.frame(vec![]);
    assert_eq!(instances(&u), 2, "the same drag places one");
    u.app.session.execute("select.set", &json!({"ids": [r]})).unwrap();
    click(&mut u, "Brand");
    assert!(styled(&u));
}

#[test]
fn dev_mode_assets_panel_accepts_no_library_updates() {
    let dir = std::env::temp_dir().join(format!("figcraft-dev-mode-updates-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Library.figcraft");
    let mut lib = Session::new();
    lib.execute("style.create", &json!({"type": "paint", "name": "Brand", "value": [{"type": "solid", "color": "#0000FF"}]})).unwrap();
    lib.execute("library.publish", &json!({})).unwrap();
    lib.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
    let mut s = Session::new();
    let added = s.execute("library.add", &json!({"path": path.to_string_lossy()})).unwrap();
    let r = id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap());
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    s.execute("library.applyStyle", &json!({"library": added["id"], "style": "Brand"})).unwrap();
    lib.execute("style.update", &json!({"style": "Brand", "value": "#00FF00"})).unwrap();
    lib.execute("library.publish", &json!({})).unwrap();
    lib.execute("file.save", &json!({})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.right_tab = crate::RightTab::Inspect;
    let updates = |u: &mut crate::layers_drag_tests::Ui| u.app.session.execute("library.updates", &json!({})).unwrap()["count"].as_u64();
    let update = |u: &mut crate::layers_drag_tests::Ui| {
        let s = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
        let at = crate::live_tests::text_center(&s, "Update");
        u.button(at, true);
        u.button(at, false);
        u.frame(vec![]);
    };
    assert_eq!(updates(&mut u), Some(1));
    update(&mut u);
    assert_eq!(updates(&mut u), Some(1), "Update in Dev Mode pulls nothing in");
    assert!(u.app.ui.toast.as_ref().is_some_and(|(m, _)| m.contains("Shift+D")));
    u.app.ui.right_tab = crate::RightTab::Design;
    update(&mut u);
    assert_eq!(updates(&mut u), Some(0), "in the design it does");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn dev_mode_publishes_no_library() {
    let mut s = Session::new();
    s.execute("style.create", &json!({"type": "paint", "name": "Brand", "value": [{"type": "solid", "color": "#0D99FF"}]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;
    u.app.ui.right_tab = crate::RightTab::Inspect;
    let s = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    let at = crate::live_tests::text_center(&s, "Publish");
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
    assert!(u.app.session.doc().unwrap().published.is_none(), "Publish in Dev Mode publishes nothing");
    assert!(u.app.ui.toast.as_ref().is_some_and(|(m, _)| m.contains("Shift+D")));
}
